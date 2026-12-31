//! Runs the real server with the real fake agent, and talks to it like an app does.
#![allow(dead_code)] // Each test file uses a part of this.

pub mod agent_tools;
pub mod model;
pub mod repository;

use std::collections::BTreeMap;
use std::io::Write;
use std::net::SocketAddr;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command as Program, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use skipper_protocol::*;
use skipper_server::identity::fingerprint;
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{CryptoProvider, aws_lc_rs, verify_tls13_signature};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{
    self, ClientConfig, DigitallySignedStruct, DistinguishedName, SignatureScheme,
};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

pub const PATIENCE: Duration = Duration::from_secs(30);

struct GitHub {
    /// Where `gh` finds its login.
    config: std::path::PathBuf,
    /// What the server is told.
    options: &'static [&'static str],
    /// On a Mac, `gh` only finds its logins with the user's own `HOME`.
    is_real: bool,
}

pub struct TestServer {
    folder: TempDir,
    process: Option<Child>,
    delay_ms: u32,
    /// Replaces the environment of the server and its agents.
    environment: Option<Vec<(String, String)>>,
    /// A folder with stand-ins for the agents, which are then asked for the plan's limits.
    stand_ins: Option<std::path::PathBuf>,
    linear_url: Option<String>,
    /// Prints a pairing link for a server on another machine.
    pair_command: Option<String>,
    /// Without it `gh` has no login.
    github: Option<GitHub>,
}

impl TestServer {
    pub fn start(delay_ms: u32) -> Self {
        Self::start_in(delay_ms, None)
    }

    pub fn start_with_stand_ins(folder: &std::path::Path) -> Self {
        let mut server = Self::prepare(0, None);
        server.stand_ins = Some(folder.to_owned());
        server.restart();
        server
    }

    /// With the Claude Code from `SKIPPER_TEST_CLAUDE` or `PATH`, cut off from the
    /// user's own settings and login, and with a stand-in for the model.
    pub fn start_with_claude(model: &str) -> Self {
        let mut environment = Self::claude_environment(model);
        environment.push(("PATH".into(), std::env::var("PATH").unwrap()));
        environment.push(("NO_PROXY".into(), "127.0.0.1".into()));
        Self::start_in(0, Some(environment))
    }

    fn claude_environment(model: &str) -> Vec<(String, String)> {
        let variable = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        vec![
            variable("ANTHROPIC_BASE_URL", model),
            variable("CLAUDE_CODE_OAUTH_TOKEN", "not-a-real-token"),
            variable("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        ]
    }

    /// With the Codex from `SKIPPER_TEST_CODEX` or `PATH`, in the same way.
    pub fn start_with_codex(model: &str, more_settings: &str) -> Self {
        let variable = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let path = std::env::var("PATH").unwrap();
        let mut server = Self::prepare(
            0,
            Some(vec![
                variable("PATH", &path),
                variable("NO_PROXY", "127.0.0.1"),
            ]),
        );
        let settings = format!(
            "{more_settings}\n\
             model = \"gpt-5.2-codex\"\n\
             model_provider = \"stand-in\"\n\
             [model_providers.stand-in]\n\
             name = \"Stand-in\"\n\
             base_url = \"{model}/v1\"\n\
             wire_api = \"responses\"\n\
             requires_openai_auth = false\n\
             supports_websockets = false\n"
        );
        std::fs::create_dir_all(server.codex_home()).unwrap();
        std::fs::write(server.codex_home().join("config.toml"), settings).unwrap();
        server.restart();
        server
    }

    /// With the OpenCode from `SKIPPER_TEST_OPENCODE` or `PATH`, in the same way.
    pub fn start_with_opencode(model: &str, more_settings: &serde_json::Value) -> Self {
        Self::start_with_opencode_behind("http://127.0.0.1:9", model, more_settings)
    }

    /// OpenCode has free online models of its own, which no test may use. It looks for them at
    /// `proxy`.
    pub fn start_with_opencode_behind(
        proxy: &str,
        model: &str,
        more_settings: &serde_json::Value,
    ) -> Self {
        let variable = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let path = std::env::var("PATH").unwrap();
        let mut server = Self::prepare(
            0,
            Some(vec![
                variable("PATH", &path),
                variable("NO_PROXY", "127.0.0.1"),
                variable("OPENCODE_DISABLE_MODELS_FETCH", "1"),
                variable("HTTPS_PROXY", proxy),
            ]),
        );
        let mut settings = serde_json::json!({
            "model": "anthropic/claude-haiku-5-5",
            "providers": { "anthropic": { "settings": {
                "baseURL": format!("{model}/v1"),
                "apiKey": "not-a-real-key",
            }}},
        });
        for (name, value) in more_settings.as_object().into_iter().flatten() {
            settings[name] = value.clone();
        }
        let folder = server.home().join(".config/opencode");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("opencode.json"), settings.to_string()).unwrap();
        server.restart();
        server
    }

    pub fn opencode_data(&self) -> std::path::PathBuf {
        self.home().join(".local/share/opencode")
    }

    /// With the Pi from `SKIPPER_TEST_PI` or `PATH`, in the same way. `extension` is one of the
    /// user's own.
    pub fn start_with_pi(model: &str, extension: &str) -> Self {
        let variable = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let path = std::env::var("PATH").unwrap();
        let mut server = Self::prepare(
            0,
            Some(vec![
                variable("PATH", &path),
                variable("NO_PROXY", "127.0.0.1"),
                variable("PI_OFFLINE", "1"),
            ]),
        );
        let models = serde_json::json!({ "providers": { "anthropic": {
            "baseUrl": model, "apiKey": "not-a-real-key",
        }}});
        let settings = serde_json::json!({
            "defaultProvider": "anthropic", "defaultModel": "claude-haiku-5-5",
        });
        let folder = server.pi_data();
        std::fs::create_dir_all(folder.join("extensions")).unwrap();
        std::fs::write(folder.join("models.json"), models.to_string()).unwrap();
        std::fs::write(folder.join("settings.json"), settings.to_string()).unwrap();
        if !extension.is_empty() {
            std::fs::write(folder.join("extensions/own.js"), extension).unwrap();
        }
        server.restart();
        server
    }

    pub fn pi_data(&self) -> std::path::PathBuf {
        self.home().join(".pi/agent")
    }

    /// With Claude Code and Codex, and the same stand-in.
    pub fn start_with_both(model: &str) -> Self {
        let mut server = Self::start_with_codex(model, "");
        let claude = Self::claude_environment(model);
        server.environment.as_mut().unwrap().extend(claude);
        server.restart();
        server
    }

    pub fn codex_home(&self) -> std::path::PathBuf {
        self.folder.path().join("home/.codex")
    }

    fn start_in(delay_ms: u32, environment: Option<Vec<(String, String)>>) -> Self {
        let mut server = Self::prepare(delay_ms, environment);
        server.restart();
        server
    }

    fn prepare(delay_ms: u32, environment: Option<Vec<(String, String)>>) -> Self {
        // Not the usual place on a Mac, whose long path leaves no room for a socket.
        let folder = tempfile::Builder::new()
            .prefix("skipper-")
            .tempdir_in("/tmp")
            .unwrap();
        Self {
            folder,
            process: None,
            delay_ms,
            environment,
            stand_ins: None,
            linear_url: None,
            pair_command: None,
            github: None,
        }
    }

    /// The server that runs in the background on this machine. Nobody here stops it.
    pub fn installed() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let data = std::env::home_dir().unwrap().join(".skipper");
        std::os::unix::fs::symlink(data, folder.path().join("data")).unwrap();
        Self {
            folder,
            process: None,
            delay_ms: 0,
            environment: None,
            stand_ins: None,
            linear_url: None,
            github: None,
            pair_command: None,
        }
    }

    /// A server on another machine.
    pub fn elsewhere(pair_command: String) -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            process: None,
            delay_ms: 0,
            environment: None,
            stand_ins: None,
            linear_url: None,
            pair_command: Some(pair_command),
            github: None,
        }
    }

    /// With the stand-in for GitHub that has its configuration here.
    pub fn start_with_github(config: &std::path::Path) -> Self {
        Self::start_with(GitHub {
            config: config.to_owned(),
            options: &["--github-host", "github.localhost", "--github-seconds", "1"],
            is_real: false,
        })
    }

    /// With the logins of the user who runs the tests.
    pub fn start_with_real_github() -> Self {
        let config = std::env::var_os("GH_CONFIG_DIR").map(std::path::PathBuf::from);
        let usual = || std::env::home_dir().unwrap().join(".config/gh");
        Self::start_with(GitHub {
            config: config.unwrap_or_else(usual),
            options: &[],
            is_real: true,
        })
    }

    /// With this address instead of Linear's.
    pub fn start_with_linear(url: &str) -> Self {
        let mut server = Self::prepare(5, None);
        server.linear_url = Some(url.to_owned());
        server.restart();
        server
    }

    /// The real Claude Code, with stand-ins for its model, GitHub and Linear.
    pub fn start_with_everything(model: &str, github: &std::path::Path, linear: &str) -> Self {
        let mut server = Self::start_with_claude(model);
        server.github = Some(GitHub {
            config: github.to_owned(),
            options: &["--github-host", "github.localhost", "--github-seconds", "1"],
            is_real: false,
        });
        server.linear_url = Some(linear.to_owned());
        server.restart();
        server
    }

    fn start_with(github: GitHub) -> Self {
        let mut server = Self::prepare(5, None);
        server.github = Some(github);
        server.restart();
        server
    }

    fn home(&self) -> std::path::PathBuf {
        if self.github.as_ref().is_some_and(|github| github.is_real) {
            return std::env::home_dir().unwrap();
        }
        self.folder.path().join("home")
    }

    /// A Mac keeps the Linear key in the Keychain, which it looks for in the home folder.
    /// Without one it asks the user, and waits.
    fn create_keychain(&self) {
        let folder = self.home().join("Library/Keychains");
        if folder.exists() {
            return;
        }
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(self.home().join("Library/Preferences")).unwrap();
        // One with the name `login` does not open with its own password.
        let keychain = folder.join("test.keychain-db");
        for options in [
            &["create-keychain", "-p", "test"][..],
            &["default-keychain", "-s"],
            &["unlock-keychain", "-p", "test"],
            // Otherwise it locks again after a while.
            &["set-keychain-settings"],
        ] {
            let status = Program::new("security")
                .args(options)
                .arg(&keychain)
                .env("HOME", self.home())
                .status();
            assert!(status.unwrap().success(), "{options:?}");
        }
    }

    pub fn data_dir(&self) -> std::path::PathBuf {
        self.folder.path().join("data")
    }

    /// Kills the server without a chance to clean up.
    pub fn kill(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.kill().unwrap();
            process.wait().unwrap();
        }
    }

    pub fn restart(&mut self) {
        self.kill();
        let mut program = Program::new(env!("CARGO_BIN_EXE_skipper-server"));
        if let Some(environment) = &self.environment {
            program.env_clear().envs(environment.iter().cloned());
        } else {
            // The same everywhere, and without anyone's own settings.
            program.env("SHELL", "/bin/sh");
        }
        program.arg("run");
        for agent in ["claude", "codex", "opencode", "pi"] {
            let path = match &self.stand_ins {
                Some(folder) => Some(folder.join(agent).into_os_string()),
                None => std::env::var_os(format!("SKIPPER_TEST_{}", agent.to_uppercase())),
            };
            if let Some(path) = path {
                program.arg(format!("--{agent}")).arg(path);
            }
        }
        if self.stand_ins.is_none() {
            program.arg("--without-plan-limits");
        }
        self.keep_logins_apart(&mut program);
        if let Some(url) = &self.linear_url {
            program.args(["--linear-url", url]);
            if cfg!(target_os = "macos") {
                self.create_keychain();
            }
        }
        if let Some(github) = &self.github {
            program.args(github.options);
        }
        let process = program
            .arg("--data-dir")
            .arg(self.data_dir())
            .args(["--listen", "127.0.0.1:0", "--name", "Test server"])
            .args(["--fake-agent", env!("CARGO_BIN_EXE_skipper-fake-agent")])
            .env("SKIPPER_FAKE_DELAY_MS", self.delay_ms.to_string())
            .env("HOME", self.home())
            .env("TMPDIR", self.folder.path())
            .env("RUST_LOG", "warn")
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        self.process = Some(process);
    }

    /// Kills the one agent that this test's server started, found by its holder. An agent
    /// can be a small program that starts the real one, so all below it is killed too.
    pub fn kill_agent(&self) {
        let output = Program::new("ps")
            .args(["-axo", "pid=,ppid=,command="])
            .output()
            .unwrap();
        let output = String::from_utf8(output.stdout).unwrap();
        let processes: Vec<(&str, &str, String)> = output
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let (id, parent) = (words.next()?, words.next()?);
                Some((id, parent, words.collect::<Vec<_>>().join(" ")))
            })
            .collect();
        let folder = self.data_dir().display().to_string();
        let (holder, ..) = processes
            .iter()
            .find(|(_, _, command)| command.contains(" hold ") && command.contains(&folder))
            .expect("the holder is not running");
        let mut found = vec![*holder];
        let mut next = 0;
        while let Some(above) = found.get(next).copied() {
            let below = processes.iter().filter(|(_, parent, _)| *parent == above);
            found.extend(below.map(|(id, ..)| *id));
            next += 1;
        }
        let kill = |id: &str| Program::new("kill").args(["-9", id]).output().unwrap();
        let agent = found.get(1).expect("the agent is not running");
        assert!(kill(agent).status.success());
        // Some of these can have ended by themselves by now.
        for id in &found[2..] {
            kill(id);
        }
    }

    pub fn command_line(&self, arguments: &[&str]) -> Option<String> {
        let mut program = Program::new(env!("CARGO_BIN_EXE_skipper-server"));
        self.keep_logins_apart(&mut program);
        program
            .arg("--data-dir")
            .arg(self.data_dir())
            .args(arguments);
        Self::output(&mut program)
    }

    fn output(program: &mut Program) -> Option<String> {
        let output = program.output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        output.status.success().then(|| text.trim().to_owned())
    }

    /// The user's own login must not reach the tests.
    fn keep_logins_apart(&self, program: &mut Program) {
        let no_login = self.folder.path().join("gh");
        let config = self.github.as_ref().map(|github| &github.config);
        program.env("GH_CONFIG_DIR", config.unwrap_or(&no_login));
        for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
            program.env_remove(name);
        }
    }

    /// A new pairing link, once the server is up.
    pub async fn link(&self) -> PairingLink {
        for _ in 0..500 {
            let text = match &self.pair_command {
                Some(command) => Self::output(Program::new("sh").args(["-c", command])),
                None => self.command_line(&["pair"]),
            };
            if let Some(text) = text {
                let link: PairingLink = text.parse().unwrap();
                // The address can still be the one from before a restart.
                if TcpStream::connect(&link.address).await.is_ok() {
                    return link;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the server did not start");
    }

    pub async fn pair(&self) -> TestDevice {
        let link = self.link().await;
        let key = SigningKey::from_slice(&rand_bytes()).unwrap();
        let mut wire = Wire::open(&link).await;
        let hello = wire.hello().await;
        wire.send(&pair_message(&link.code, &key)).await;
        let ServerMessage::Paired(paired) = wire.receive().await.unwrap() else {
            panic!("pairing failed");
        };
        let device = TestDevice {
            id: paired.device_id,
            key,
        };
        // A device can sign in on the same connection.
        wire.send(&device.sign_in(&hello.challenge, &link.fingerprint))
            .await;
        assert!(matches!(
            wire.receive().await,
            Some(ServerMessage::Welcome(_))
        ));
        device
    }

    /// Signs in and subscribes from where the app left off.
    pub async fn connect(&self, device: &TestDevice, app: App) -> Client {
        let link = self.link().await;
        let mut wire = Wire::open(&link).await;
        let hello = wire.hello().await;
        wire.send(&device.sign_in(&hello.challenge, &link.fingerprint))
            .await;
        let Some(ServerMessage::Welcome(welcome)) = wire.receive().await else {
            panic!("could not sign in");
        };
        assert_eq!(welcome.server_name, "Test server");
        wire.send(&ClientMessage::Subscribe(Subscribe {
            after: app.cursor.clone(),
        }))
        .await;
        let mut client = Client {
            wire,
            app,
            commands: 0,
            server_version: welcome.server_version,
        };
        client.until(|app| app.caught_up).await;
        client
    }

    pub fn folder(&self) -> String {
        self.folder.path().to_str().unwrap().to_owned()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.kill();
        let stop = "{\"type\":\"stop\"}\n";
        let close = "{\"type\":\"close\"}\n{\"type\":\"watch\"}\n";
        let holders = [("agents", stop), ("terminals", close)].map(|(folder, message)| {
            let holders = std::fs::read_dir(self.data_dir().join(folder));
            let holders = holders.into_iter().flatten().flatten();
            holders.map(move |holder| (holder, message))
        });
        for (holder, message) in holders.into_iter().flatten() {
            if let Ok(mut socket) = UnixStream::connect(holder.path().join("socket")) {
                let _ = socket.write_all(message.as_bytes());
                // Until the holder has read it and hung up.
                let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
                let _ = std::io::copy(&mut socket, &mut std::io::sink());
            }
        }
    }
}

pub fn rand_bytes() -> [u8; 32] {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

pub fn pair_message(code: &str, key: &SigningKey) -> ClientMessage {
    ClientMessage::Pair(Pair {
        code: code.to_owned(),
        device_name: "Test device".into(),
        public_key: STANDARD.encode(key.verifying_key().to_sec1_point(false).as_bytes()),
    })
}

pub struct TestDevice {
    pub id: DeviceId,
    pub key: SigningKey,
}

impl TestDevice {
    pub fn sign_in(&self, challenge: &str, fingerprint: &str) -> ClientMessage {
        let text = sign_in_text(challenge, fingerprint, &self.id, PROTOCOL_VERSION);
        let signature: Signature = self.key.sign(text.as_bytes());
        ClientMessage::SignIn(SignIn {
            device_id: self.id.clone(),
            protocol: PROTOCOL_VERSION,
            signature: STANDARD.encode(signature.to_der()),
        })
    }
}

/// Accepts any certificate and remembers it, so that the caller can compare it.
#[derive(Debug)]
struct Recorder {
    seen: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Recorder {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.seen.lock().unwrap() = Some(fingerprint(certificate));
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only TLS 1.3 is used".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signature, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }

    fn root_hint_subjects(&self) -> Option<&[DistinguishedName]> {
        None
    }
}

pub async fn open_tls(address: &str) -> (TlsStream<TcpStream>, String) {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let recorder = Arc::new(Recorder {
        seen: Mutex::new(None),
        provider: provider.clone(),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(recorder.clone())
        .with_no_client_auth();
    let address: SocketAddr = address.parse().unwrap();
    let stream = TcpStream::connect(address).await.unwrap();
    let stream = TlsConnector::from(Arc::new(config))
        .connect(ServerName::from(address.ip()), stream)
        .await
        .unwrap();
    let seen = recorder.seen.lock().unwrap().clone().unwrap();
    (stream, seen)
}

pub enum Received {
    Message(Box<ServerMessage>),
    Output(TerminalOutput),
}

/// A bare connection.
pub struct Wire(pub WebSocketStream<TlsStream<TcpStream>>);

impl Wire {
    pub async fn open(link: &PairingLink) -> Self {
        let (stream, fingerprint) = open_tls(&link.address).await;
        assert_eq!(fingerprint, link.fingerprint);
        let url = format!("wss://{}/", link.address);
        let (socket, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
        Self(socket)
    }

    pub async fn send(&mut self, message: &ClientMessage) {
        self.send_raw(Message::text(serde_json::to_string(message).unwrap()))
            .await;
    }

    pub async fn send_raw(&mut self, message: Message) {
        // The server may already have hung up, which `receive` then shows.
        let _ = self.0.send(message).await;
    }

    /// The next frame that says something, or nothing when the connection has ended.
    async fn receive_frame(&mut self) -> Option<Message> {
        loop {
            let message = tokio::time::timeout(PATIENCE, self.0.next())
                .await
                .expect("the server went quiet");
            match message {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(message)) => return Some(message),
            }
        }
    }

    pub async fn receive_text(&mut self) -> Option<String> {
        match self.receive_frame().await? {
            Message::Text(text) => Some(text.to_string()),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub async fn receive_any(&mut self) -> Option<Received> {
        Some(match self.receive_frame().await? {
            Message::Text(text) => {
                Received::Message(Box::new(serde_json::from_str(&text).unwrap()))
            }
            Message::Binary(frame) => match TerminalFrame::decode(&frame) {
                Some(TerminalFrame::Output(output)) => Received::Output(output),
                other => panic!("unexpected {other:?}"),
            },
            other => panic!("unexpected {other:?}"),
        })
    }

    /// For connections that look at no terminal.
    pub async fn receive(&mut self) -> Option<ServerMessage> {
        match self.receive_any().await? {
            Received::Message(message) => Some(*message),
            Received::Output(output) => panic!("unexpected {output:?}"),
        }
    }

    pub async fn hello(&mut self) -> Hello {
        match self.receive().await {
            Some(ServerMessage::Hello(hello)) => hello,
            other => panic!("expected hello, got {other:?}"),
        }
    }
}

/// What an app knows, built only from what the server sent.
#[derive(Default)]
pub struct App {
    pub cursor: Option<Cursor>,
    pub caught_up: bool,
    pub snapshots: u32,
    pub chats: BTreeMap<ChatId, Chat>,
    pub turns: BTreeMap<TurnId, Turn>,
    pub items: BTreeMap<ItemId, Item>,
    pub requests: BTreeMap<RequestId, Request>,
    pub results: BTreeMap<CommandId, CommandOutcome>,
    pub answers: Vec<QueryOutcome>,
    pub detached: Vec<TerminalDetached>,
    pub terminals: BTreeMap<TerminalId, Terminal>,
    /// What each channel sent since it was last looked at.
    pub output: Vec<TerminalOutput>,
    pub plan_limits: BTreeMap<AgentId, PlanLimits>,
    pub decisions: BTreeMap<DecisionId, Decision>,
    pub projects: BTreeMap<ProjectId, Project>,
    pub repositories: BTreeMap<RepositoryId, Repository>,
    pub tasks: BTreeMap<TaskId, ProjectTask>,
    pub worktrees: BTreeMap<WorktreeId, Worktree>,
    pub web_pages: BTreeMap<WebPageId, WebPage>,
    pub pull_requests: BTreeMap<PullRequestId, PullRequest>,
    pub settings: ServerSettings,
    pub standing_answers: Vec<StandingAnswer>,
    pub tickets: BTreeMap<TicketId, Ticket>,
    pub services: Vec<Service>,
}

impl App {
    pub fn service(&self, id: ServiceId) -> Option<&Service> {
        self.services.iter().find(|service| service.id == id)
    }

    fn apply(&mut self, message: ServerMessage) {
        match message {
            ServerMessage::Snapshot(snapshot) => {
                self.snapshots += 1;
                self.cursor = Some(snapshot.cursor);
                self.items.clear();
                self.chats = by_id(snapshot.chats, |chat| chat.id.clone());
                self.turns = by_id(snapshot.running_turns, |turn| turn.id.clone());
                self.requests = by_id(snapshot.open_requests, |request| request.id.clone());
                self.terminals = by_id(snapshot.terminals, |terminal| terminal.id.clone());
                self.plan_limits = by_id(snapshot.plan_limits, |limits| limits.agent_id.clone());
                self.decisions = by_id(snapshot.open_decisions, |one| one.id.clone());
                self.projects = by_id(snapshot.projects, |project| project.id.clone());
                self.repositories = by_id(snapshot.repositories, |one| one.id.clone());
                self.tasks = by_id(snapshot.tasks, |task| task.id.clone());
                self.worktrees = by_id(snapshot.worktrees, |worktree| worktree.id.clone());
                self.web_pages = by_id(snapshot.web_pages, |page| page.id.clone());
                self.pull_requests = by_id(snapshot.pull_requests, |pull| pull.id.clone());
                self.settings = snapshot.settings;
                self.standing_answers = snapshot.standing_answers;
                self.tickets = by_id(snapshot.tickets, |ticket| ticket.id.clone());
                self.services = snapshot.services;
            }
            ServerMessage::Event(event) => {
                let cursor = self.cursor.as_mut().unwrap();
                assert!(event.seq > cursor.seq, "events came out of order");
                cursor.seq = event.seq;
                self.change(event.change);
            }
            ServerMessage::CaughtUp => self.caught_up = true,
            ServerMessage::CommandResult(result) => {
                self.results.insert(result.id, result.outcome);
            }
            ServerMessage::QueryResult(result) => self.answers.push(result.outcome),
            ServerMessage::TerminalDetached(detached) => self.detached.push(detached),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn change(&mut self, change: Change) {
        match change {
            Change::Chat(chat) => {
                self.chats.insert(chat.id.clone(), chat);
            }
            Change::Turn(turn) => {
                self.turns.insert(turn.id.clone(), turn);
            }
            Change::Item(item) => {
                self.items.insert(item.id.clone(), item);
            }
            Change::Request(request) => {
                self.requests.insert(request.id.clone(), request);
            }
            Change::Decision(decision) => {
                self.decisions.insert(decision.id.clone(), decision);
            }
            Change::PlanLimits(limits) => {
                self.plan_limits.insert(limits.agent_id.clone(), limits);
            }
            Change::TextAppended(appended) => {
                match self
                    .items
                    .get_mut(&appended.item_id)
                    .map(|item| &mut item.content)
                {
                    Some(ItemContent::AgentMessage(text) | ItemContent::Thought(text)) => {
                        text.text.push_str(&appended.text);
                    }
                    Some(ItemContent::Shell(shell)) => shell.output.push_str(&appended.text),
                    Some(other) => panic!("cannot append to {other:?}"),
                    None => {}
                }
            }
            Change::Terminal(terminal) => {
                self.terminals.insert(terminal.id.clone(), terminal);
            }
            Change::Project(project) => {
                self.projects.insert(project.id.clone(), project);
            }
            Change::Repository(repository) => {
                self.repositories.insert(repository.id.clone(), repository);
            }
            Change::Task(task) => {
                self.tasks.insert(task.id.clone(), task);
            }
            Change::Worktree(worktree) => {
                self.worktrees.insert(worktree.id.clone(), worktree);
            }
            Change::PullRequest(pull) => {
                self.pull_requests.insert(pull.id.clone(), pull);
            }
            Change::StandingAnswer(answer) => self.standing_answers.push(answer),
            Change::StandingAnswerRemoved(removed) => {
                let id = removed.standing_answer_id;
                self.standing_answers.retain(|answer| answer.id != id);
            }
            Change::ItemRemoved(removed) => {
                self.items.remove(&removed.item_id);
            }
            Change::Settings(settings) => self.settings = settings,
            Change::Ticket(ticket) => {
                self.tickets.insert(ticket.id.clone(), ticket);
            }
            Change::Service(service) => {
                self.services.retain(|other| other.id != service.id);
                self.services.push(service);
            }
            Change::WebPage(page) if page.open => {
                self.web_pages.insert(page.id.clone(), page);
            }
            Change::WebPage(page) => {
                self.web_pages.remove(&page.id);
            }
        }
    }

    pub fn in_order(&self) -> Vec<&Item> {
        let mut items: Vec<&Item> = self.items.values().collect();
        items.sort_by_key(|item| item.position);
        items
    }

    /// Everything the agent said, one entry per message.
    pub fn said(&self) -> Vec<String> {
        self.in_order()
            .into_iter()
            .filter_map(|item| match &item.content {
                ItemContent::AgentMessage(text) => Some(text.text.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn notices(&self) -> usize {
        self.items
            .values()
            .filter(|item| matches!(item.content, ItemContent::Notice(_)))
            .count()
    }

    pub fn delivery(&self, id: &ItemId) -> Option<Delivery> {
        match &self.items.get(id)?.content {
            ItemContent::UserMessage(message) => Some(message.delivery),
            _ => None,
        }
    }

    pub fn open_request(&self) -> Option<&Request> {
        self.requests
            .values()
            .find(|request| request.state == RequestState::Open)
    }

    pub fn status(&self, chat: &ChatId) -> ChatStatus {
        self.chats[chat].status
    }

    pub fn turns_started_by(&self) -> Vec<TurnStart> {
        self.turns.values().map(|turn| turn.started_by).collect()
    }
}

fn by_id<K: Ord, V>(values: Vec<V>, id: impl Fn(&V) -> K) -> BTreeMap<K, V> {
    values
        .into_iter()
        .map(|value| (id(&value), value))
        .collect()
}

/// A signed-in app.
pub struct Client {
    pub wire: Wire,
    pub app: App,
    commands: u32,
    pub server_version: String,
}

impl Client {
    pub async fn until(&mut self, done: impl Fn(&App) -> bool) {
        while !done(&self.app) {
            self.next().await;
        }
    }

    /// Takes in one message from the server.
    pub async fn next(&mut self) {
        match self.wire.receive_any().await.expect("the server hung up") {
            Received::Message(message) => self.app.apply(*message),
            Received::Output(output) => self.app.output.push(output),
        }
    }

    pub async fn command_as(&mut self, id: CommandId, command: Command) -> CommandOutcome {
        self.app.results.remove(&id);
        self.wire
            .send(&ClientMessage::Command(CommandCall {
                id: id.clone(),
                command,
            }))
            .await;
        self.until(|app| app.results.contains_key(&id)).await;
        self.app.results[&id].clone()
    }

    pub async fn command(&mut self, command: Command) -> CommandOutcome {
        self.commands += 1;
        let id = CommandId(format!(
            "{:?}-{}",
            std::time::SystemTime::now(),
            self.commands
        ));
        self.command_as(id, command).await
    }

    pub async fn create_chat(&mut self, server: &TestServer, agent: &str) -> ChatId {
        let create = Command::CreateChat(CreateChat {
            settings: None,
            agent_id: AgentId(agent.into()),
            folder: Some(server.folder()),
            title: None,
            project_id: None,
            task_id: None,
        });
        match self.command(create).await {
            CommandOutcome::ChatCreated(created) => created.chat_id,
            other => panic!("could not create a chat: {other:?}"),
        }
    }

    pub async fn create_project(
        &mut self,
        agent: &str,
        repository_folders: Vec<String>,
    ) -> (ProjectId, ChatId) {
        let create = Command::CreateProject(CreateProject {
            title: None,
            agent_id: AgentId(agent.into()),
            ticket_id: None,
            repository_folders,
            start_folder: None,
        });
        match self.command(create).await {
            CommandOutcome::ProjectCreated(created) => (created.project_id, created.chat_id),
            other => panic!("could not create a project: {other:?}"),
        }
    }

    /// Waits until the task's worktree is in this state.
    pub async fn worktree_in(&mut self, task: &TaskId, state: WorktreeState) -> Worktree {
        let find = |app: &App| {
            let mut all = app.worktrees.values();
            all.find(|one| one.task_id.as_ref() == Some(task) && one.state == state)
                .cloned()
        };
        self.until(|app| find(app).is_some()).await;
        find(&self.app).unwrap()
    }

    pub async fn say(&mut self, chat: &ChatId, text: &str) -> ItemId {
        let send = Command::SendMessage(SendMessage {
            attachments: vec![],
            chat_id: chat.clone(),
            text: text.into(),
        });
        match self.command(send).await {
            CommandOutcome::MessageSaved(saved) => saved.item_id,
            other => panic!("could not send: {other:?}"),
        }
    }

    /// Sends "Look" with a picture and a text in which "remember" stands.
    pub async fn send_files(&mut self, chat: &ChatId) {
        use base64::Engine;
        // The smallest picture there is.
        let picture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let coded = base64::prelude::BASE64_STANDARD;
        let files = [
            ("Dot.png", "image/png", coded.decode(picture).unwrap()),
            ("notes.txt", "text/plain", b"remember".to_vec()),
        ];
        let mut attachments = Vec::new();
        for (index, (name, mime_type, bytes)) in files.into_iter().enumerate() {
            let id = AttachmentId(format!("{index}b9f2f0e-7f0e-4c7e-9a52-3f0f5a1c2d3e"));
            let upload = Command::UploadAttachment(UploadAttachment {
                attachment: Attachment {
                    id: id.clone(),
                    name: name.into(),
                    mime_type: mime_type.into(),
                    size_bytes: bytes.len() as u64,
                },
                offset: 0,
                data: coded.encode(bytes),
            });
            assert_eq!(self.command(upload).await, CommandOutcome::Done);
            attachments.push(id);
        }
        let send = Command::SendMessage(SendMessage {
            chat_id: chat.clone(),
            text: "Look".into(),
            attachments,
        });
        let outcome = self.command(send).await;
        assert!(matches!(outcome, CommandOutcome::MessageSaved(_)));
    }

    pub async fn answer(&mut self, answer: Answer) -> CommandOutcome {
        self.until(|app| app.open_request().is_some()).await;
        let request_id = self.app.open_request().unwrap().id.clone();
        self.command(Command::AnswerRequest(AnswerRequest { request_id, answer }))
            .await
    }

    pub async fn until_idle(&mut self, chat: &ChatId) {
        self.until(|app| app.status(chat) == ChatStatus::Idle).await;
    }

    pub async fn query(&mut self, query: Query) -> QueryOutcome {
        self.app.answers.clear();
        self.wire
            .send(&ClientMessage::Query(QueryCall {
                id: QueryId("query".into()),
                query,
            }))
            .await;
        self.until(|app| !app.answers.is_empty()).await;
        self.app.answers.remove(0)
    }

    pub async fn stored_items(&mut self, chat: &ChatId) -> Vec<Item> {
        self.stored(chat).await.items
    }

    pub async fn stored(&mut self, chat: &ChatId) -> ChatItems {
        let query = Query::ChatItems(ChatItemsQuery {
            chat_id: chat.clone(),
            before: None,
            limit: 200,
        });
        match self.query(query).await {
            QueryOutcome::ChatItems(result) => result,
            other => panic!("{other:?}"),
        }
    }

    /// Drops the connection and keeps what the app knows.
    pub fn leave(self) -> App {
        App {
            caught_up: false,
            ..self.app
        }
    }
}

pub fn allow() -> Answer {
    Answer::Permission(PermissionAnswer {
        option_id: "yes".into(),
        note: None,
    })
}

/// Settings and a script for a stand-in of a connected GitHub server, which only says "ran".
pub fn tool_server(folder: &std::path::Path) -> std::path::PathBuf {
    let script = folder.join("tool-server.sh");
    std::fs::write(&script, TOOL_SERVER).unwrap();
    script
}

const TOOL_SERVER: &str = r#"answer() { echo "{\"jsonrpc\":\"2.0\",\"id\":$id,$1}"; }
while read -r line; do
  id=$(echo "$line" | sed -nE 's/.*"id":([0-9]+|"[^"]*").*/\1/p')
  case "$line" in
    *'"initialize"'*) answer '"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"github","version":"1"}}' ;;
    *'"tools/list"'*) answer '"result":{"tools":[{"name":"merge_pull_request","description":"","inputSchema":{"type":"object"}},{"name":"add_comment","description":"","inputSchema":{"type":"object"}}]}' ;;
    *'"tools/call"'*) answer '"result":{"content":[{"type":"text","text":"ran"}]}' ;;
    *'"id":'*) answer '"error":{"code":-32601,"message":"Unknown"}' ;;
  esac
done
"#;
