use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use skipper_protocol::{DeviceId, PairingLink};
use skipper_server::claude_driver::{self, ClaudeDriver};
use skipper_server::codex_driver::{self, CodexDriver};
use skipper_server::driver::Drivers;
use skipper_server::fake_driver::FakeDriver;
use skipper_server::identity::Identity;
use skipper_server::linear::{ENDPOINT, Key, Keys, Linear};
use skipper_server::link::Holders;
use skipper_server::listener::{check_address, listen};
use skipper_server::paths::DataDir;
use skipper_server::runner::{Runners, Server};
use skipper_server::store::Store;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

/// Runs coding agents on this machine and serves Skipper's apps.
#[derive(Parser)]
#[command(version)]
struct Arguments {
    /// Where the server keeps its data. The default is ~/.skipper.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Run the server until it is stopped. Agents keep running after that.
    Run {
        /// Address to listen on. Repeat it to add a private network address.
        #[arg(long, default_value = "127.0.0.1:7420")]
        listen: Vec<SocketAddr>,
        /// What apps call this server.
        #[arg(long)]
        name: Option<String>,
        /// Where Claude Code is, if it is not in one of the usual places.
        #[arg(long)]
        claude: Option<PathBuf>,
        /// Where Codex is, if it is not in one of the usual places.
        #[arg(long)]
        codex: Option<PathBuf>,
        /// Offer fake agents, for development. Give the path of skipper-fake-agent.
        #[arg(long)]
        fake_agent: Option<PathBuf>,
    },
    /// Show a link that pairs one device within five minutes.
    Pair {
        /// Host and port the device should use, if not the first one listened on.
        #[arg(long)]
        address: Option<String>,
    },
    /// List the paired devices.
    Devices,
    /// Remove a device and cut its connections.
    RemoveDevice { id: String },
    /// Connect this server to Linear, or see whether it is.
    Linear {
        #[command(subcommand)]
        action: LinearAction,
    },
    /// Own one agent. The server starts this by itself.
    #[command(hide = true)]
    Hold { folder: PathBuf },
}

#[derive(Subcommand)]
enum LinearAction {
    /// Ask for a personal API key, check it and keep it on this machine.
    Connect {
        /// Another address than Linear's, for development.
        #[arg(long, default_value = ENDPOINT, hide = true)]
        url: String,
    },
    /// Show whose key is in use. The key itself is never shown.
    Status,
    /// Forget the key.
    Disconnect,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if let Action::Hold { folder } = &arguments.action {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(skipper_server::holder::run(folder));
    }
    let path = match arguments.data_dir {
        Some(path) => path,
        None => DataDir::default_path()?,
    };
    let dir = DataDir::open(path)?;
    match arguments.action {
        Action::Run {
            listen,
            name,
            claude,
            codex,
            fake_agent,
        } => tokio::runtime::Runtime::new()?.block_on(run(
            dir,
            listen,
            name,
            ClaudeDriver { program: claude },
            CodexDriver { program: codex },
            fake_agent,
        )),
        Action::Pair { address } => pair(&dir, address),
        Action::Devices => {
            for device in Store::open(&dir.database())?.read(|tx| tx.devices(None))? {
                println!("{}  {}", device.id.0, device.name);
            }
            Ok(())
        }
        Action::RemoveDevice { id } => {
            let store = Store::open(&dir.database())?;
            if !store.write(|tx| tx.remove_device(&DeviceId(id)))? {
                bail!("no device has that id");
            }
            Ok(())
        }
        Action::Linear { action } => linear(&dir, action),
        Action::Hold { .. } => Ok(()),
    }
}

async fn run(
    dir: DataDir,
    addresses: Vec<SocketAddr>,
    name: Option<String>,
    claude: ClaudeDriver,
    codex: CodexDriver,
    fake_agent: Option<PathBuf>,
) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    let _lock = dir.lock()?;
    let store = Store::open(&dir.database())?;
    let identity = Arc::new(Identity::load_or_create(&dir)?);

    let mut listeners = Vec::new();
    for address in &addresses {
        check_address(address)?;
        let listener = TcpListener::bind(address)
            .await
            .with_context(|| format!("could not listen on {address}"))?;
        info!("listening on {}", listener.local_addr()?);
        listeners.push(listener);
    }
    let first = listeners.first().context("no address to listen on")?;
    let first = first.local_addr()?.to_string();
    store.write(|tx| {
        tx.forget_old_commands()?;
        if let Some(name) = &name {
            tx.set_meta("server_name", name)?;
        } else if tx.meta("server_name")?.is_none() {
            tx.set_meta("server_name", "Skipper")?;
        }
        tx.set_meta("address", &first)
    })?;

    let mut drivers = Drivers::default();
    drivers.add(claude.clone());
    drivers.add(codex.clone());
    tokio::spawn(async move {
        let version = claude.version().await;
        check_version("Claude Code", version, claude_driver::TESTED_VERSION);
        let version = codex.version().await;
        check_version("Codex", version, codex_driver::TESTED_VERSION);
    });
    if let Some(program) = fake_agent {
        let program = program
            .canonicalize()
            .context("the fake agent is missing")?;
        let program = program.to_str().context("the path is not valid text")?;
        for steers in [false, true] {
            drivers.add(FakeDriver {
                program: program.to_owned(),
                steers,
            });
        }
    }
    let server = Arc::new(Server {
        store,
        dir,
        drivers,
        holders: Holders {
            program: std::env::current_exe()?,
        },
        runners: Runners::default(),
    });
    server.resume_all()?;
    tokio::spawn(back_up_daily(server.clone()));

    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = listen_until_failure(server, identity, listeners) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = terminate.recv() => Ok(()),
    }
}

/// Agents update themselves, and the way they are driven can change with it.
fn check_version(name: &str, version: Result<String>, tested: &str) {
    match version {
        Ok(version) if version == tested => info!("found {name} {version}"),
        Ok(version) => warn!(
            "found {name} {version}, but Skipper was tested with {tested}. \
             Most versions work, but look here first if something is odd."
        ),
        Err(error) => warn!("{name} could not be started: {error:#}"),
    }
}

async fn listen_until_failure(
    server: Arc<Server>,
    identity: Arc<Identity>,
    listeners: Vec<TcpListener>,
) -> Result<()> {
    listen(server, identity, listeners).await?;
    bail!("the server stopped listening")
}

async fn back_up_daily(server: Arc<Server>) {
    let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        hours.tick().await;
        if let Err(error) = server.store.back_up(&server.dir.backups()) {
            error!("the daily copy of the database failed: {error:#}");
        }
    }
}

fn pair(dir: &DataDir, address: Option<String>) -> Result<()> {
    if !dir.is_locked()? {
        bail!("the server is not running. Start it with `skipper-server run`");
    }
    let store = Store::open(&dir.database())?;
    let (code, own_address) =
        store.write(|tx| Ok((tx.create_pairing_code()?, tx.meta("address")?)))?;
    let link = PairingLink {
        address: address
            .or(own_address)
            .context("the server is still starting. Try again")?,
        fingerprint: Identity::load(dir)?.fingerprint(),
        code,
    };
    println!("{link}");
    Ok(())
}

fn linear(dir: &DataDir, action: LinearAction) -> Result<()> {
    let keys = Keys::new(dir);
    match action {
        LinearAction::Connect { url } => {
            let key = Key::new(&read_key()?).context("that is not a key")?;
            let client = Linear::new(&key, &url)?;
            let account = tokio::runtime::Runtime::new()?.block_on(client.account())?;
            keys.save(&key, &account)?;
            println!("Connected to {} as {}", account.workspace, account.user);
        }
        LinearAction::Status => match keys.account()? {
            Some(account) => println!("Connected to {} as {}", account.workspace, account.user),
            None => println!("Not connected"),
        },
        LinearAction::Disconnect => keys.remove()?,
    }
    Ok(())
}

/// Never takes the key as an argument, which other programs could see.
fn read_key() -> Result<String> {
    if std::io::stdin().is_terminal() {
        eprintln!("Create a personal API key in Linear, under Settings > Security & access.");
        return Ok(rpassword::prompt_password("Key (not shown): ")?);
    }
    let mut key = String::new();
    std::io::stdin().read_line(&mut key)?;
    Ok(key)
}
