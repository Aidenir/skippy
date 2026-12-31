use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use qrcode::{EcLevel, QrCode, render::unicode::Dense1x2};
use semver::Version;
use skipper_protocol::{DeviceId, PairingLink};
use skipper_server::acp_driver::AcpDriver;
use skipper_server::agent_tools;
use skipper_server::agent_tools::ToolsOf;
use skipper_server::asks_first;
use skipper_server::awake::{self, keep_awake};
use skipper_server::background::{self, Service};
use skipper_server::changes::ReadChanges;
use skipper_server::claude_driver::{self, ClaudeDriver};
use skipper_server::codex_driver::{self, CodexDriver};
use skipper_server::download::{self, RELEASES, Releases};
use skipper_server::driver::Drivers;
use skipper_server::fake_driver::FakeDriver;
use skipper_server::fixes::look_after_fixes;
use skipper_server::github::{self, Gh};
use skipper_server::identity::Identity;
use skipper_server::install::{
    Installer, Outcome, Trial, read_json, wait_for_other_installer, write_json,
};
use skipper_server::linear::{ENDPOINT, Key, Keys, Linear};
use skipper_server::linear_service::LinearService;
use skipper_server::link::Holders;
use skipper_server::listener::{check_address, listen};
use skipper_server::opencode::{self, OpenCode};
use skipper_server::options::KnownOptions;
use skipper_server::paths::DataDir;
use skipper_server::pi_driver::{self, PiDriver};
use skipper_server::plan_limits;
use skipper_server::runner::{Runners, Server};
use skipper_server::setup::look_after_setups;
use skipper_server::store::Store;
use skipper_server::updater::Updater;
use skipper_server::versions::{self, AgentVersions};
use skipper_server::web_pages::look_after_web_pages;
use skipper_server::worktrees::look_after_worktrees;
use tokio::net::{TcpListener, UnixListener};
use tokio::signal::unix::{SignalKind, signal};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// A large database can take a while to bring up to date.
const START_PATIENCE: Duration = Duration::from_secs(120);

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
// There is only ever one of these.
#[expect(clippy::large_enum_variant)]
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
        /// Where OpenCode is, if it is not in one of the usual places.
        #[arg(long)]
        opencode: Option<PathBuf>,
        /// Where Pi is, if it is not in one of the usual places.
        #[arg(long)]
        pi: Option<PathBuf>,
        /// Offer fake agents, for development. Give the path of skipper-fake-agent.
        #[arg(long)]
        fake_agent: Option<PathBuf>,
        /// Do not read the limits of the user's plans, for tests.
        #[arg(long, hide = true)]
        without_plan_limits: bool,
        /// Another address than Linear's, for development.
        #[arg(long, default_value = ENDPOINT, hide = true)]
        linear_url: String,
        /// Where releases are, for tests.
        #[arg(long, hide = true, default_value = RELEASES)]
        releases: String,
        /// The GitHub whose login apps are shown.
        #[arg(long, hide = true, default_value = "github.com")]
        github_host: String,
        /// How often to look at GitHub.
        #[arg(long, hide = true, default_value = "60")]
        github_seconds: u64,
    },
    /// Show a link that pairs one device within five minutes.
    Pair {
        /// Host and port the device should use, if not the first one listened on.
        #[arg(long)]
        address: Option<String>,
        /// Also show the link as a code that a phone can scan.
        #[arg(long)]
        qr: bool,
    },
    /// Show or change which GitHub account this server uses. It starts as the active
    /// account of gh, and stays the same when gh switches to another one.
    GithubAccount {
        /// The name of an account that gh is signed in to.
        account: Option<String>,
        #[arg(long, hide = true, default_value = "github.com")]
        github_host: String,
    },
    /// List the paired devices.
    Devices,
    /// Remove a device and cut its connections.
    RemoveDevice { id: String },
    /// Run this version in the background from now on, also after a restart of the
    /// machine. It takes over from an older version, and leaves a newer one in place.
    Install {
        /// Do nothing if this version already failed to start here.
        #[arg(long)]
        skip_failed: bool,
        /// Options for `run`, after `--`. Without any, the ones from before stay.
        #[arg(last = true)]
        options: Vec<String>,
    },
    /// Download the newest version and run it in the background.
    Update {
        /// Where releases are, for tests.
        #[arg(long, hide = true, default_value = RELEASES)]
        from: String,
    },
    /// Stop the server in the background for good. Its data stays.
    Uninstall,
    /// Connect this server to Linear, or see whether it is.
    Linear {
        #[command(subcommand)]
        action: LinearAction,
    },
    /// Own one agent. The server starts this by itself.
    #[command(hide = true)]
    Hold { folder: PathBuf },
    /// Own one terminal. The server starts this by itself.
    #[command(hide = true)]
    HoldTerminal { folder: PathBuf },
    /// Run a shell in the terminal that is the input. The holder starts this by itself.
    #[command(hide = true)]
    BecomeShell { shell: PathBuf },
    /// Give an agent Skipper's tools. The agent starts this by itself.
    #[command(hide = true)]
    Tools {
        socket: PathBuf,
        /// For a chat outside a project.
        #[arg(long)]
        quick: bool,
        /// For a project's own chat.
        #[arg(long, conflicts_with = "quick")]
        project: bool,
    },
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
    if let Action::HoldTerminal { folder } = &arguments.action {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(skipper_server::terminals::holder::run(folder));
    }
    if let Action::BecomeShell { shell } = &arguments.action {
        return skipper_server::terminals::shell::become_shell(shell);
    }
    if let Action::Tools {
        socket,
        quick,
        project,
    } = &arguments.action
    {
        let of = match (quick, project) {
            (true, _) => ToolsOf::QuickChat,
            (_, true) => ToolsOf::ProjectChat,
            _ => ToolsOf::TaskChat,
        };
        return skipper_server::tools_program::run(socket, of);
    }
    let path = match arguments.data_dir {
        Some(path) => path,
        None => DataDir::default_path()?,
    };
    let dir = DataDir::open(path)?;
    asks_first::protect(dir.path());
    match arguments.action {
        Action::Run {
            listen,
            name,
            claude,
            codex,
            opencode,
            pi,
            fake_agent,
            linear_url,
            releases,
            github_host,
            github_seconds,
            without_plan_limits,
        } => {
            let github = github::Settings {
                gh: Gh::default(),
                host: github_host,
                interval: Duration::from_secs(github_seconds),
            };
            let pi = PiDriver::new(pi, dir.path())?;
            tokio::runtime::Runtime::new()?.block_on(run(
                dir,
                listen,
                name,
                Agents {
                    claude: ClaudeDriver { program: claude },
                    codex: CodexDriver { program: codex },
                    opencode: opencode::driver(opencode),
                    pi,
                    fake: fake_agent,
                    reads_plan_limits: !without_plan_limits,
                },
                linear_url,
                releases,
                github,
            ))
        }
        Action::Pair { address, qr } => pair(&dir, address, qr),
        Action::GithubAccount {
            account,
            github_host,
        } => {
            let settings = github::Settings {
                gh: Gh::default(),
                host: github_host,
                interval: Duration::ZERO,
            };
            let store = Store::open(&dir.database())?;
            let account = tokio::runtime::Runtime::new()?
                .block_on(github::choose_account(&store, &settings, account))?;
            println!("{}", account.as_deref().unwrap_or("none yet"));
            Ok(())
        }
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
        Action::Install {
            skip_failed,
            options,
        } => install(&dir, &std::env::current_exe()?, skip_failed, options),
        Action::Update { from } => update(&dir, &from),
        Action::Uninstall => {
            let service = background_service(&dir, Vec::new())?;
            service.stop()?;
            service.remove()
        }
        Action::Linear { action } => linear(&dir, action),
        Action::Hold { .. }
        | Action::HoldTerminal { .. }
        | Action::BecomeShell { .. }
        | Action::Tools { .. } => Ok(()),
    }
}

/// The server in the background, started with these options for `run`.
fn background_service(dir: &DataDir, options: Vec<String>) -> Result<Box<dyn Service>> {
    background::for_this_machine(background::Options {
        data_dir: dir.path().to_owned(),
        arguments: options,
    })
}

fn install(dir: &DataDir, program: &Path, skip_failed: bool, options: Vec<String>) -> Result<()> {
    // Goes on when the app or terminal that started it is closed.
    let _ = nix::unistd::setsid();
    // Until the options are saved, so that no other installer works with old ones.
    let only_one = wait_for_other_installer(dir)?;
    let old_options: Vec<String> = read_json(&dir.service())?.unwrap_or_default();
    let new_options = !options.is_empty() && options != old_options;
    let options = if new_options { options } else { old_options };
    let service = background_service(dir, options.clone())?;
    let installer = Installer {
        dir,
        service: service.as_ref(),
        patience: START_PATIENCE,
        new_options,
        only_one,
    };
    match installer.install(program, skip_failed)? {
        Outcome::AlreadyRunning => println!("This version is already running."),
        Outcome::KeptNewer(version) => println!("The newer version {version} stays."),
        Outcome::SkippedFailed => println!("This version did not start before. Skipped."),
        Outcome::Installed(version) => {
            // Only now, because options that do not work must not reach the next update.
            write_json(&dir.service(), &options)?;
            println!("Skipper's server {version} is running.");
        }
        Outcome::WentBack { version, reason } => {
            bail!("version {version} did not start, so everything is as it was before: {reason}")
        }
    }
    Ok(())
}

fn update(dir: &DataDir, from: &str) -> Result<()> {
    let own: Version = env!("CARGO_PKG_VERSION").parse()?;
    let folder = tempfile::tempdir_in(dir.path())?;
    let releases = Releases {
        address: from.to_owned(),
        public_key: download::public_key()?,
    };
    let download = releases.download_newer(&own, folder.path());
    match tokio::runtime::Runtime::new()?.block_on(download)? {
        Some(program) => install(dir, &program, false, Vec::new()),
        None => {
            println!("There is nothing newer than {own}.");
            Ok(())
        }
    }
}

struct Agents {
    claude: ClaudeDriver,
    codex: CodexDriver,
    opencode: AcpDriver<OpenCode>,
    pi: PiDriver,
    fake: Option<PathBuf>,
    reads_plan_limits: bool,
}

async fn run(
    dir: DataDir,
    addresses: Vec<SocketAddr>,
    name: Option<String>,
    agents: Agents,
    linear_url: String,
    releases: String,
    github: github::Settings,
) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    let _lock = dir.lock()?;
    let trial = Trial::begin(&dir)?;
    let reads_plan_limits = agents.reads_plan_limits;
    let prepared = prepare(dir, addresses, name, agents, linear_url, releases, github).await;
    if let (Some(trial), Err(error)) = (&trial, &prepared) {
        trial.fail(error);
    }
    let (server, identity, listeners) = prepared?;
    // Everything up to here can be undone. From here on, apps and agents see it.
    if let Some(trial) = trial {
        trial.pass().await?;
    }
    // The data folder's lock is ours, so an old socket belongs to a server that is gone.
    let tools = server.dir.tools_socket();
    let _ = std::fs::remove_file(&tools);
    tokio::spawn(agent_tools::serve(
        server.clone(),
        UnixListener::bind(&tools).context("could not listen for agents")?,
    ));
    server.resume_all()?;
    server.resume_terminals()?;
    tokio::spawn(look_after_data(server.clone()));
    tokio::spawn(plan_limits::watch(server.clone(), reads_plan_limits));
    if cfg!(target_os = "macos") {
        let store = server.store.clone();
        tokio::spawn(async move { keep_awake(store, Path::new(awake::PROGRAM)).await });
    }
    tokio::spawn(look_after_worktrees(server.clone()));
    tokio::spawn(look_after_setups(server.clone()));
    tokio::spawn(look_after_web_pages(server.clone()));
    tokio::spawn(look_after_fixes(server.clone()));
    let linear = server.clone();
    tokio::spawn(async move { linear.linear.run().await });
    tokio::spawn(github::connect(server.clone()));

    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = listen_until_failure(server, identity, listeners) => result,
        _ = tokio::signal::ctrl_c() => Ok(()),
        _ = terminate.recv() => Ok(()),
    }
}

/// Gets everything ready that can go wrong, without talking to an app or an agent.
async fn prepare(
    dir: DataDir,
    addresses: Vec<SocketAddr>,
    name: Option<String>,
    agents: Agents,
    linear_url: String,
    releases: String,
    github: github::Settings,
) -> Result<(Arc<Server>, Arc<Identity>, Vec<TcpListener>)> {
    let releases = Releases {
        address: releases,
        public_key: download::public_key()?,
    };
    let store = Arc::new(Store::open(&dir.database())?);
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
            tx.set_meta("server_name", &machine_name())?;
        }
        tx.set_meta("address", &first)
    })?;

    let mut drivers = Drivers::default();
    let Agents {
        claude,
        codex,
        opencode,
        pi,
        fake,
        ..
    } = agents;
    drivers.add(claude.clone());
    drivers.add(codex.clone());
    drivers.add(opencode.clone());
    drivers.add(pi.clone());
    let versions = Arc::new(AgentVersions::default());
    let found = versions.clone();
    tokio::spawn(async move {
        loop {
            let version = claude.version().await;
            found.found(
                "claude",
                "Claude Code",
                version,
                claude_driver::TESTED_VERSION,
            );
            let version = codex.version().await;
            found.found("codex", "Codex", version, codex_driver::TESTED_VERSION);
            let version = opencode.0.version().await;
            found.found("opencode", "OpenCode", version, opencode::TESTED_VERSION);
            found.found("pi", "Pi", pi.version().await, pi_driver::TESTED_VERSION);
            tokio::time::sleep(versions::LOOK_EVERY).await;
        }
    });
    if let Some(program) = fake {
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
        linear: LinearService::new(store.clone(), Keys::new(&dir), linear_url),
        updater: Updater::new(store.clone(), dir.clone(), releases),
        store,
        dir,
        drivers,
        versions,
        cloning: Default::default(),
        holders: Holders {
            program: std::env::current_exe()?,
        },
        runners: Runners::default(),
        github,
        read_changes: ReadChanges::default(),
        options: KnownOptions::default(),
    });
    Ok((server, identity, listeners))
}

fn machine_name() -> String {
    let name = nix::unistd::gethostname().unwrap_or_default();
    let name = name.to_string_lossy();
    match name.split('.').next() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => "Skipper".to_owned(),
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

async fn look_after_data(server: Arc<Server>) {
    let mut hours = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        hours.tick().await;
        if let Err(error) = server.store.back_up(&server.dir.backups()) {
            error!("the daily copy of the database failed: {error:#}");
        }
        match server.store.write(|tx| tx.forget_old_attachments()) {
            Ok(old) => old.iter().for_each(|attachment| {
                let _ = std::fs::remove_file(server.dir.attachment(attachment));
            }),
            Err(error) => error!("old files could not be removed: {error:#}"),
        }
    }
}

fn pair(dir: &DataDir, address: Option<String>, qr: bool) -> Result<()> {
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
    if qr {
        println!("{}", scannable(&link.to_string())?);
    }
    println!("{link}");
    Ok(())
}

/// Draws a code that a camera can read, in black on white whatever colors the terminal has.
fn scannable(text: &str) -> Result<String> {
    let code = QrCode::with_error_correction_level(text, EcLevel::L)?;
    let drawing = code.render::<Dense1x2>().build();
    let lines = drawing
        .lines()
        .map(|line| format!("\x1b[30;107m{line}\x1b[0m\n"));
    Ok(lines.collect())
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
