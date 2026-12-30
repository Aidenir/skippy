//! What someone without a paired device can get, which should be nothing.

mod common;

use std::time::Duration;

use common::{App, TestServer, Wire, open_tls, pair_message, rand_bytes};
use p256::ecdsa::SigningKey;
use skipper_protocol::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

fn new_key() -> SigningKey {
    SigningKey::from_slice(&rand_bytes()).unwrap()
}

fn text(message: &ClientMessage) -> Message {
    Message::text(serde_json::to_string(message).unwrap())
}

/// Sends one message on a new connection, and checks that a refusal is all it brings.
async fn assert_refused(link: &PairingLink, message: Message, reason: RefusedReason) {
    let mut wire = Wire::open(link).await;
    let hello: serde_json::Value =
        serde_json::from_str(&wire.receive_text().await.unwrap()).unwrap();
    let hello = hello["data"].as_object().unwrap();
    let keys: Vec<&String> = hello.keys().collect();
    assert_eq!(keys, ["challenge", "newestProtocol", "oldestProtocol"]);

    wire.send_raw(message.clone()).await;
    assert_eq!(
        wire.receive().await,
        Some(ServerMessage::Refused(Refused { reason })),
        "after {message:?}"
    );
    assert_eq!(wire.receive().await, None, "after {message:?}");
}

#[tokio::test]
async fn an_unpaired_device_gets_nothing_beyond_pairing() {
    let server = TestServer::start(10);
    // There is something to find.
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    let link = server.link().await;

    let query = |query| {
        ClientMessage::Query(QueryCall {
            id: QueryId("1".into()),
            query,
        })
    };
    let command = |command| {
        ClientMessage::Command(CommandCall {
            id: CommandId("1".into()),
            command,
        })
    };
    let not_allowed = [
        text(&ClientMessage::Subscribe(Subscribe { after: None })),
        text(&query(Query::Devices)),
        text(&query(Query::ChatItems(ChatItemsQuery {
            chat_id: chat.clone(),
            before: None,
            limit: 10,
        }))),
        text(&command(Command::SendMessage(SendMessage {
            attachments: vec![],
            chat_id: chat.clone(),
            text: "hello".into(),
        }))),
        text(&command(Command::RemoveDevice(RemoveDevice {
            device_id: device.id.clone(),
        }))),
        text(&ClientMessage::AttachTerminal(AttachTerminal {
            terminal_id: TerminalId("1".into()),
            channel: 1,
            after: None,
        })),
        Message::binary(terminal_input()),
        Message::text("not json"),
        Message::text("{}"),
        Message::binary(vec![1, 2, 3]),
    ];
    for message in not_allowed {
        assert_refused(&link, message, RefusedReason::BadMessage).await;
    }

    let wrong_code = pair_message("a-guess", &new_key());
    assert_refused(&link, text(&wrong_code), RefusedReason::PairingFailed).await;

    // The right device with the wrong key, and a device nobody paired.
    let stranger = common::TestDevice {
        id: device.id.clone(),
        key: new_key(),
    };
    let nobody = common::TestDevice {
        id: DeviceId("nobody".into()),
        key: new_key(),
    };
    for device in [stranger, nobody] {
        let mut wire = Wire::open(&link).await;
        let hello = wire.hello().await;
        wire.send(&device.sign_in(&hello.challenge, &link.fingerprint))
            .await;
        let refused = ServerMessage::Refused(Refused {
            reason: RefusedReason::SignInFailed,
        });
        assert_eq!(wire.receive().await, Some(refused));
        assert_eq!(wire.receive().await, None);
    }

    // None of it changed anything.
    assert_eq!(client.stored_items(&chat).await, []);
    let QueryOutcome::Devices(devices) = client.query(Query::Devices).await else {
        panic!("no devices");
    };
    assert_eq!(devices.devices.len(), 1);
    assert!(devices.devices[0].is_this_device);
}

#[tokio::test]
async fn pairing_alone_does_not_open_anything() {
    let server = TestServer::start(10);
    let link = server.link().await;
    let mut wire = Wire::open(&link).await;
    wire.hello().await;
    wire.send(&pair_message(&link.code, &new_key())).await;
    assert!(matches!(
        wire.receive().await,
        Some(ServerMessage::Paired(_))
    ));
    wire.send(&ClientMessage::Subscribe(Subscribe { after: None }))
        .await;
    let refused = ServerMessage::Refused(Refused {
        reason: RefusedReason::BadMessage,
    });
    assert_eq!(wire.receive().await, Some(refused));
}

#[tokio::test]
async fn a_signature_works_for_one_connection_and_one_server() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let link = server.link().await;
    let mut wire = Wire::open(&link).await;
    let hello = wire.hello().await;
    let right = device.sign_in(&hello.challenge, &link.fingerprint);
    let other_server = device.sign_in(&hello.challenge, &"ab".repeat(32));

    assert_refused(&link, text(&right), RefusedReason::SignInFailed).await;
    wire.send(&other_server).await;
    let refused = ServerMessage::Refused(Refused {
        reason: RefusedReason::SignInFailed,
    });
    assert_eq!(wire.receive().await, Some(refused));

    let ClientMessage::SignIn(sign_in) = right else {
        unreachable!()
    };
    let newer = ClientMessage::SignIn(SignIn {
        protocol: PROTOCOL_VERSION + 1,
        ..sign_in
    });
    assert_refused(&link, text(&newer), RefusedReason::UnsupportedProtocol).await;
}

#[tokio::test]
async fn a_pairing_code_works_once() {
    let server = TestServer::start(10);
    let link = server.link().await;
    // A key that cannot be used does not cost the code.
    let ClientMessage::Pair(pair) = pair_message(&link.code, &new_key()) else {
        unreachable!()
    };
    let bad_key = ClientMessage::Pair(Pair {
        public_key: "AAAA".into(),
        ..pair
    });
    assert_refused(&link, text(&bad_key), RefusedReason::PairingFailed).await;

    let mut wire = Wire::open(&link).await;
    wire.hello().await;
    wire.send(&pair_message(&link.code, &new_key())).await;
    assert!(matches!(
        wire.receive().await,
        Some(ServerMessage::Paired(_))
    ));
    let again = pair_message(&link.code, &new_key());
    assert_refused(&link, text(&again), RefusedReason::PairingFailed).await;
}

#[tokio::test]
async fn removing_a_device_cuts_it_off_at_once() {
    let server = TestServer::start(10);
    let first = server.pair().await;
    let second = server.pair().await;
    let mut keeps = server.connect(&first, App::default()).await;
    let mut loses = server.connect(&second, App::default()).await;

    let remove = Command::RemoveDevice(RemoveDevice {
        device_id: second.id.clone(),
    });
    assert_eq!(keeps.command(remove).await, CommandOutcome::Done);
    let removed = ServerMessage::Refused(Refused {
        reason: RefusedReason::DeviceRemoved,
    });
    let answer = tokio::time::timeout(Duration::from_secs(3), after_news(&mut loses.wire)).await;
    assert_eq!(answer.unwrap(), Some(removed.clone()));
    assert_eq!(loses.wire.receive().await, None);

    // The command line program can do the same.
    assert!(
        server
            .command_line(&["remove-device", &first.id.0])
            .is_some()
    );
    let answer = tokio::time::timeout(Duration::from_secs(3), after_news(&mut keeps.wire)).await;
    assert_eq!(answer.unwrap(), Some(removed));

    let link = server.link().await;
    let mut wire = Wire::open(&link).await;
    let hello = wire.hello().await;
    wire.send(&second.sign_in(&hello.challenge, &link.fingerprint))
        .await;
    let refused = ServerMessage::Refused(Refused {
        reason: RefusedReason::SignInFailed,
    });
    assert_eq!(wire.receive().await, Some(refused));
}

#[tokio::test]
async fn a_removed_device_gets_no_answer_without_subscribing_either() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let link = server.link().await;
    let mut wire = Wire::open(&link).await;
    let hello = wire.hello().await;
    wire.send(&device.sign_in(&hello.challenge, &link.fingerprint))
        .await;
    let welcome = wire.receive().await;
    assert!(matches!(welcome, Some(ServerMessage::Welcome(_))));

    let removed = server.command_line(&["remove-device", &device.id.0]);
    assert!(removed.is_some());
    // This one is answered without a look in the database.
    let query = ClientMessage::Query(QueryCall {
        id: QueryId("folders".into()),
        query: Query::FindFolders(FindFoldersQuery {
            text: "/".into(),
            repositories_only: false,
            limit: 10,
        }),
    });
    wire.send(&query).await;
    let refused = ServerMessage::Refused(Refused {
        reason: RefusedReason::DeviceRemoved,
    });
    assert_eq!(wire.receive().await, Some(refused));
}

/// News can come at any time, such as whether the server is signed in to GitHub.
async fn after_news(wire: &mut Wire) -> Option<ServerMessage> {
    loop {
        match wire.receive().await {
            Some(ServerMessage::Event(_)) => {}
            other => return other,
        }
    }
}

/// Sends raw HTTP and returns everything that comes back.
async fn http(address: &str, request: &str) -> String {
    let (mut stream, _) = open_tls(address).await;
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(15), stream.read_to_end(&mut answer))
        .await
        .expect("the server kept the connection");
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn browsers_and_other_programs_get_nothing() {
    let server = TestServer::start(10);
    let address = server.link().await.address;

    let page = http(&address, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
    assert!(!page.contains("200 OK"), "{page}");
    assert!(!page.to_lowercase().contains("skipper"), "{page}");

    let upgrade = |path: &str, extra: &str| {
        format!(
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\n\
             Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{extra}\r\n"
        )
    };
    for request in [
        upgrade("/", "Origin: https://localhost\r\n"),
        upgrade("/", "Origin: null\r\n"),
        upgrade("/other", ""),
    ] {
        let answer = http(&address, &request).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        assert!(!answer.contains("challenge"), "{answer}");
    }

    // Without encryption there is no answer in plain text.
    let mut stream = TcpStream::connect(&address).await.unwrap();
    stream.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    assert!(!String::from_utf8_lossy(&answer).contains("HTTP"));
}

#[tokio::test]
async fn the_server_does_not_listen_everywhere() {
    let folder = tempfile::tempdir().unwrap();
    for address in ["0.0.0.0:0", "[::]:0"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_skipper-server"))
            .arg("--data-dir")
            .arg(folder.path())
            .args(["run", "--listen", address])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let errors = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(errors.contains("every network"), "{errors}");
    }
}

fn terminal_input() -> Vec<u8> {
    TerminalFrame::Input {
        channel: 1,
        bytes: b"ls\n".to_vec(),
    }
    .encode()
}

#[tokio::test]
async fn what_is_not_built_yet_says_so() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    for command in [
        Command::OpenTerminal(OpenTerminal {
            place: TerminalPlace::Folder("/".into()),
            columns: 80,
            rows: 24,
        }),
        Command::ConnectLinear(ConnectLinear {
            api_key: Secret("example".into()),
        }),
    ] {
        let CommandOutcome::Failed(failure) = client.command(command).await else {
            panic!("it worked");
        };
        assert_eq!(failure.reason, FailureReason::Unsupported);
    }

    // Bytes for a terminal that is gone are ignored, because they can cross its end.
    client
        .wire
        .send_raw(Message::binary(terminal_input()))
        .await;
    client
        .wire
        .send(&ClientMessage::AttachTerminal(AttachTerminal {
            terminal_id: TerminalId("1".into()),
            channel: 7,
            after: None,
        }))
        .await;
    client.until(|app| !app.detached.is_empty()).await;
    assert_eq!(client.app.detached[0].channel, 7);
    assert_eq!(client.app.detached[0].reason, DetachReason::Unsupported);
}
