//! Replacing the server by another version, with the real server and a stand-in for
//! launchd and systemd.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Program};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{App, TestServer};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use skipper_protocol::*;
use skipper_server::background::Service;
use skipper_server::install::{Installer, Outcome, version_of, wait_for_other_installer};
use skipper_server::paths::DataDir;

const SERVER: &str = env!("CARGO_BIN_EXE_skipper-server");

/// Starts the server like a service manager does. A definition is a shell command.
struct TestService {
    data_dir: PathBuf,
    definition: PathBuf,
    process: Mutex<Option<Child>>,
}

impl Service for TestService {
    fn definition(&self) -> anyhow::Result<Option<String>> {
        Ok(std::fs::read_to_string(&self.definition).ok())
    }

    fn describe(&self, program: &Path) -> anyhow::Result<String> {
        Ok(format!(
            "exec {} --data-dir {} run --listen 127.0.0.1:0 --name 'Test server' --fake-agent {}",
            program.display(),
            self.data_dir.display(),
            env!("CARGO_BIN_EXE_skipper-fake-agent"),
        ))
    }

    fn stop(&self) -> anyhow::Result<()> {
        if let Some(mut process) = self.process.lock().unwrap().take() {
            let _ = kill(Pid::from_raw(process.id() as i32), Signal::SIGTERM);
            process.wait()?;
        }
        Ok(())
    }

    fn start(&self, definition: &str) -> anyhow::Result<()> {
        std::fs::write(&self.definition, definition)?;
        let process = Program::new("sh")
            .args(["-c", definition])
            .env("SKIPPER_FAKE_DELAY_MS", "20")
            .env("RUST_LOG", "warn")
            .spawn()?;
        *self.process.lock().unwrap() = Some(process);
        Ok(())
    }

    fn remove(&self) -> anyhow::Result<()> {
        Ok(std::fs::remove_file(&self.definition)?)
    }
}

struct Machine {
    /// Only for its folder and for talking to the server. The service runs the server.
    server: TestServer,
    dir: DataDir,
    service: TestService,
}

impl Machine {
    fn new() -> Self {
        let mut server = TestServer::start(20);
        server.kill();
        let dir = DataDir::open(server.data_dir()).unwrap();
        let service = TestService {
            data_dir: server.data_dir(),
            definition: Path::new(&server.folder()).join("definition"),
            process: Mutex::new(None),
        };
        Self {
            server,
            dir,
            service,
        }
    }

    /// A program that says it is `version`. `run` is what it does in place of running.
    fn version(&self, version: &str, run: &str) -> PathBuf {
        let path = Path::new(&self.server.folder()).join(format!("server-{version}"));
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then echo skipper-server {version}; exit; fi\n\
             database=$2/skipper.db\n\
             {run}\n"
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    fn good(&self, version: &str) -> PathBuf {
        self.version(version, &format!("exec {SERVER} \"$@\""))
    }

    fn install(&self, program: &Path) -> anyhow::Result<Outcome> {
        self.installer().install(program, false)
    }

    fn installer(&self) -> Installer<'_> {
        Installer {
            dir: &self.dir,
            service: &self.service,
            patience: Duration::from_secs(10),
            new_options: false,
            only_one: wait_for_other_installer(&self.dir).unwrap(),
        }
    }

    fn current(&self) -> String {
        let version = self.installer().current_version().unwrap().unwrap();
        format!("{}.{}.{}", version.major, version.minor, version.patch)
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = self.service.stop();
    }
}

fn installed(version: &str) -> Outcome {
    Outcome::Installed(version.parse().unwrap())
}

fn words(app: &App) -> usize {
    app.said().join("").split_whitespace().count()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_works_on_through_updates_good_and_bad() {
    let machine = Machine::new();
    assert_eq!(
        machine.install(&machine.good("1.0.0")).unwrap(),
        installed("1.0.0")
    );
    let device = machine.server.pair().await;
    let mut client = machine.server.connect(&device, App::default()).await;
    let chat = client.create_chat(&machine.server, "fake").await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 10).await;
    let mut app = client.leave();

    let broken = [
        // Says why.
        machine.version("2.0.0", &format!("exec {SERVER} \"$@\" --listen 0.0.0.0:1")),
        // Ruins the database, and says nothing.
        machine.version(
            "2.0.1",
            "rm -f $database-wal $database-shm; echo ruined > $database; exit 1",
        ),
        machine.good("2.0.2"),
    ];
    for (index, program) in broken.iter().enumerate() {
        let outcome = machine.install(program).unwrap();
        match (index, outcome) {
            (0, Outcome::WentBack { reason, .. }) => {
                assert!(reason.contains("every network"), "{reason}");
                assert_eq!(machine.current(), "1.0.0");
            }
            (1, Outcome::WentBack { reason, .. }) => {
                assert!(reason.contains("did not start within"), "{reason}");
                assert_eq!(machine.current(), "1.0.0");
            }
            (2, Outcome::Installed(_)) => assert_eq!(machine.current(), "2.0.2"),
            (_, outcome) => panic!("{outcome:?}"),
        }
        // The same agent goes on, and the app gets every word exactly once.
        let mut client = machine.server.connect(&device, app).await;
        let seen = words(&client.app);
        client.until(|app| words(app) > seen + 10).await;
        app = client.leave();
        let count = words(&app);
        let expected: String = (1..=count).map(|number| format!("{number} ")).collect();
        assert_eq!(app.said(), [expected]);
        assert_eq!(app.turns_started_by(), [TurnStart::Message]);
        assert_eq!(app.notices(), 0);
        assert_eq!(app.snapshots, 1, "the app had to start over");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_newer_versions_are_installed() {
    let machine = Machine::new();
    let first = machine.good("1.0.0");
    assert_eq!(machine.install(&first).unwrap(), installed("1.0.0"));
    assert_eq!(machine.install(&first).unwrap(), Outcome::AlreadyRunning);
    let older = machine.install(&machine.good("0.9.0")).unwrap();
    assert!(matches!(older, Outcome::KeptNewer(_)));

    // The same version starts again when its options change.
    let mut installer = machine.installer();
    installer.new_options = true;
    let restarted = installer.install(&first, false).unwrap();
    assert_eq!(restarted, installed("1.0.0"));
    drop(installer);

    // It starts again when something else stopped it.
    machine.service.stop().unwrap();
    // On a Mac the lock can outlast the server for a moment. An installer waits for it too.
    let deadline = Instant::now() + Duration::from_secs(5);
    while machine.dir.is_locked().unwrap() {
        assert!(Instant::now() < deadline, "something still holds the lock");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(machine.install(&first).unwrap(), installed("1.0.0"));

    let broken = machine.version("2.0.0", &format!("exec {SERVER} \"$@\" --listen 0.0.0.0:1"));
    assert!(matches!(
        machine.install(&broken).unwrap(),
        Outcome::WentBack { .. }
    ));
    let again = machine.installer().install(&broken, true).unwrap();
    assert_eq!(again, Outcome::SkippedFailed);

    // Not a server at all. Nothing is stopped for it.
    let other = machine.version("3.0.0", "exit 1");
    std::fs::write(&other, "#!/bin/sh\necho something else\n").unwrap();
    assert!(machine.install(&other).is_err());
    assert_eq!(machine.current(), "1.0.0");
    assert!(machine.dir.is_locked().unwrap());
}

#[test]
fn a_program_that_is_still_open_for_writing_gets_a_moment() {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("server");
    std::fs::write(&program, "#!/bin/sh\necho skipper-server 1.0.0\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&program)
        .unwrap();
    let closing = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(writer);
    });
    assert_eq!(version_of(&program).unwrap().to_string(), "1.0.0");
    closing.join().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_installer_finishes_what_a_dead_one_left() {
    let machine = Machine::new();
    machine.install(&machine.good("1.0.0")).unwrap();
    let device = machine.server.pair().await;

    // The installer dies while the new version is on its way to failing.
    let ruin = "rm -f $database-wal $database-shm; echo ruined > $database; exit 1";
    let broken = machine.version("2.0.0", ruin);
    let mut installer = machine.installer();
    installer.patience = Duration::from_secs(1);
    let switch = machine.dir.switch();
    let saved = std::thread::scope(|scope| {
        let watching = scope.spawn(|| {
            loop {
                if let Ok(text) = std::fs::read(&switch) {
                    return text;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        installer.install(&broken, false).unwrap();
        watching.join().unwrap()
    });
    drop(installer);
    machine.service.stop().unwrap();
    std::fs::write(machine.dir.database(), "ruined").unwrap();
    std::fs::write(&switch, saved).unwrap();

    let outcome = machine.install(&machine.good("1.0.0")).unwrap();
    assert_eq!(outcome, Outcome::AlreadyRunning);
    machine.server.connect(&device, App::default()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_version_that_does_not_start_leaves_nothing_behind() {
    let machine = Machine::new();
    let _ = std::fs::remove_file(machine.dir.database());
    let broken = machine.version("1.0.0", &format!("exec {SERVER} \"$@\" --listen 0.0.0.0:1"));
    let outcome = machine.install(&broken).unwrap();
    assert!(matches!(outcome, Outcome::WentBack { .. }));
    assert!(!machine.dir.database().exists());
    assert!(!machine.dir.current().exists());
    assert_eq!(machine.service.definition().unwrap(), None);
}

/// The first installs were made by hand, with the program somewhere else.
#[tokio::test(flavor = "multi_thread")]
async fn it_takes_over_from_a_server_that_was_set_up_by_hand() {
    let machine = Machine::new();
    let by_hand = machine.service.describe(Path::new(SERVER)).unwrap();
    machine.service.start(&by_hand).unwrap();
    let device = machine.server.pair().await;

    let broken = machine.version("1.0.0", &format!("exec {SERVER} \"$@\" --listen 0.0.0.0:1"));
    let outcome = machine.install(&broken).unwrap();
    assert!(matches!(outcome, Outcome::WentBack { .. }));
    assert_eq!(machine.service.definition().unwrap(), Some(by_hand));
    machine.server.connect(&device, App::default()).await;

    let outcome = machine.install(&machine.good("1.0.1")).unwrap();
    assert_eq!(outcome, installed("1.0.1"));
    machine.server.connect(&device, App::default()).await;
}
