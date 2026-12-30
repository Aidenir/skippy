use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::{StatusCode, header};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tracing::{debug, warn};

use crate::connection::Connection;
use crate::identity::Identity;
use crate::runner::Server;

/// Connections that have not signed in yet. Signed-in devices do not count.
const MAX_STRANGERS: usize = 64;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

pub type Socket = WebSocketStream<tokio_rustls::server::TlsStream<TcpStream>>;

/// Refuses addresses that would open the server to every network the machine is on.
pub fn check_address(address: &SocketAddr) -> Result<()> {
    let everywhere = match address.ip() {
        IpAddr::V4(ip) => ip.is_unspecified(),
        IpAddr::V6(ip) => ip.is_unspecified() || ip.to_ipv4_mapped().is_some(),
    };
    if everywhere {
        bail!("{address} would listen on every network. Give one private address instead");
    }
    Ok(())
}

pub async fn listen(
    server: Arc<Server>,
    identity: Arc<Identity>,
    listeners: Vec<TcpListener>,
) -> Result<()> {
    let tls = TlsAcceptor::from(identity.tls_config()?);
    let strangers = Arc::new(Semaphore::new(MAX_STRANGERS));
    let mut tasks = tokio::task::JoinSet::new();
    for listener in listeners {
        let (server, identity) = (server.clone(), identity.clone());
        let (tls, strangers) = (tls.clone(), strangers.clone());
        tasks.spawn(async move {
            loop {
                let stream = match listener.accept().await {
                    Ok((stream, _)) => stream,
                    Err(error) => {
                        warn!("could not accept a connection: {error}");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                };
                let Ok(permit) = strangers.clone().try_acquire_owned() else {
                    continue;
                };
                let (server, tls) = (server.clone(), tls.clone());
                let fingerprint = identity.fingerprint();
                tokio::spawn(async move {
                    if let Err(error) = serve(server, tls, stream, fingerprint, permit).await {
                        debug!("a connection ended: {error:#}");
                    }
                });
            }
        });
    }
    tasks.join_next().await;
    Ok(())
}

async fn serve(
    server: Arc<Server>,
    tls: TlsAcceptor,
    stream: TcpStream,
    fingerprint: String,
    permit: OwnedSemaphorePermit,
) -> Result<()> {
    stream.set_nodelay(true)?;
    let socket = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        let stream = tls.accept(stream).await?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let socket =
            tokio_tungstenite::accept_hdr_async_with_config(stream, check_request, Some(config))
                .await?;
        anyhow::Ok(socket)
    })
    .await??;
    Connection::new(server, socket, fingerprint)
        .run(permit)
        .await
}

/// Only web browsers send an origin, and a web page has no business here.
#[allow(clippy::result_large_err)] // The library decides the type.
fn check_request(request: &Request, response: Response) -> Result<Response, ErrorResponse> {
    if request.headers().contains_key(header::ORIGIN) || request.uri().path() != "/" {
        let mut refusal = ErrorResponse::new(None);
        *refusal.status_mut() = StatusCode::FORBIDDEN;
        return Err(refusal);
    }
    Ok(response)
}
