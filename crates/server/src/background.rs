//! Keeps the server running in the background: launchd on a Mac, systemd on Linux.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

const LABEL: &str = "io.github.aidenir.skipper.server";
const UNIT: &str = "skipper.service";
/// Shells can take a while to load everything a user has set up.
const SHELL_PATIENCE: Duration = Duration::from_secs(15);

/// Whoever starts the server at login, and again when it stops.
pub trait Service {
    /// What the service manager is told at the moment. Nothing if it knows no server.
    fn definition(&self) -> Result<Option<String>>;
    /// A definition that runs `program`.
    fn describe(&self, program: &Path) -> Result<String>;
    /// Stops the server and not its agents. Does nothing when it is not running.
    fn stop(&self) -> Result<()>;
    /// Saves the definition and starts the server with it.
    fn start(&self, definition: &str) -> Result<()>;
    /// Forgets about the server, which has to be stopped already.
    fn remove(&self) -> Result<()>;
}

/// What the server is started with.
#[derive(Debug, Clone)]
pub struct Options {
    pub data_dir: PathBuf,
    /// Added after `run`.
    pub arguments: Vec<String>,
}

impl Options {
    fn command(&self, program: &Path) -> Result<Vec<String>> {
        let mut command = vec![text(program)?, "--data-dir".into(), text(&self.data_dir)?];
        command.push("run".into());
        command.extend(self.arguments.iter().cloned());
        Ok(command)
    }
}

pub fn for_this_machine(options: Options) -> Result<Box<dyn Service>> {
    let home = std::env::home_dir().context("this user has no home folder")?;
    Ok(if cfg!(target_os = "macos") {
        Box::new(Launchd { home, options })
    } else {
        Box::new(Systemd { home, options })
    })
}

struct Launchd {
    home: PathBuf,
    options: Options,
}

impl Launchd {
    fn file(&self) -> PathBuf {
        let folder = self.home.join("Library/LaunchAgents");
        folder.join(format!("{LABEL}.plist"))
    }

    fn domain() -> String {
        format!("gui/{}", nix::unistd::getuid())
    }

    fn is_loaded() -> Result<bool> {
        let target = format!("{}/{LABEL}", Self::domain());
        Ok(run("launchctl", &["print", &target])?.is_none())
    }
}

impl Service for Launchd {
    fn definition(&self) -> Result<Option<String>> {
        read(&self.file())
    }

    fn describe(&self, program: &Path) -> Result<String> {
        let command: String = self
            .options
            .command(program)?
            .iter()
            .map(|part| format!("\t\t<string>{}</string>\n", escape_xml(part)))
            .collect();
        let path = search_path(|| {
            let old = self.definition().ok()??;
            let (_, rest) = old.split_once("<key>PATH</key>")?;
            let (_, rest) = rest.split_once("<string>")?;
            Some(unescape_xml(rest.split_once("</string>")?.0))
        });
        let logs = self.home.join("Library/Logs/Skipper");
        std::fs::create_dir_all(&logs)?;
        let log = escape_xml(&text(&logs.join("server.log"))?);
        let path = escape_xml(&path);
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
{command}	</array>
	<key>EnvironmentVariables</key>
	<dict>
		<key>PATH</key>
		<string>{path}</string>
	</dict>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<true/>
	<key>AbandonProcessGroup</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#
        ))
    }

    fn stop(&self) -> Result<()> {
        if !Self::is_loaded()? {
            return Ok(());
        }
        let target = format!("{}/{LABEL}", Self::domain());
        let failure = run("launchctl", &["bootout", &target])?;
        // It can return before the server is gone, and complain although it worked.
        let deadline = Instant::now() + Duration::from_secs(30);
        while Self::is_loaded()? {
            if Instant::now() >= deadline {
                bail!("could not stop the server: {}", failure.unwrap_or_default());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    fn start(&self, definition: &str) -> Result<()> {
        let file = self.file();
        write(&file, definition)?;
        let (domain, file) = (Self::domain(), text(&file)?);
        run("launchctl", &["enable", &format!("{domain}/{LABEL}")])?;
        // launchd refuses for a moment after the old one was stopped.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let Some(failure) = run("launchctl", &["bootstrap", &domain, &file])? else {
                return Ok(());
            };
            if Instant::now() >= deadline {
                bail!("could not start the server: {failure}");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn remove(&self) -> Result<()> {
        remove(&self.file())
    }
}

struct Systemd {
    home: PathBuf,
    options: Options,
}

impl Systemd {
    fn file(&self) -> PathBuf {
        let folder = std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| self.home.join(".config"), PathBuf::from);
        folder.join("systemd/user").join(UNIT)
    }
}

impl Service for Systemd {
    fn definition(&self) -> Result<Option<String>> {
        read(&self.file())
    }

    fn describe(&self, program: &Path) -> Result<String> {
        let command: Vec<String> = self
            .options
            .command(program)?
            .iter()
            .map(|part| quote_unit(&part.replace('$', "$$")))
            .collect();
        let path = search_path(|| {
            let old = self.definition().ok()??;
            let (_, rest) = old.split_once("Environment=\"PATH=")?;
            let (path, _) = rest.split_once("\"\n")?;
            Some(unquote_unit(path))
        });
        Ok(format!(
            "[Unit]\n\
             Description=Skipper server\n\
             StartLimitIntervalSec=0\n\
             \n\
             [Service]\n\
             ExecStart={}\n\
             Environment={}\n\
             Restart=always\n\
             RestartSec=2\n\
             # Agents keep running while the server is replaced.\n\
             KillMode=process\n\
             \n\
             [Install]\n\
             WantedBy=default.target\n",
            command.join(" "),
            quote_unit(&format!("PATH={path}")),
        ))
    }

    fn stop(&self) -> Result<()> {
        if self.definition()?.is_none() {
            return Ok(());
        }
        systemctl(&["stop", UNIT])
    }

    fn start(&self, definition: &str) -> Result<()> {
        write(&self.file(), definition)?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", UNIT])?;
        systemctl(&["restart", UNIT])
    }

    fn remove(&self) -> Result<()> {
        if self.definition()?.is_some() {
            systemctl(&["disable", UNIT])?;
        }
        remove(&self.file())?;
        systemctl(&["daemon-reload"])
    }
}

fn systemctl(arguments: &[&str]) -> Result<()> {
    let arguments = [&["--user"], arguments].concat();
    match run("systemctl", &arguments)? {
        None => Ok(()),
        Some(failure) => bail!("systemctl {} failed: {failure}", arguments.join(" ")),
    }
}

/// Returns what the program complained about, if it failed.
fn run(program: &str, arguments: &[&str]) -> Result<Option<String>> {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("could not run {program}"))?;
    if output.status.success() {
        return Ok(None);
    }
    let complaint = String::from_utf8_lossy(&output.stderr);
    Ok(Some(format!("{} ({})", complaint.trim(), output.status)))
}

/// The folders where agents find their tools. Service managers and apps only know a
/// few, so this asks the user's shell. The old definition is the next best source.
fn search_path(old: impl FnOnce() -> Option<String>) -> String {
    shell_path()
        .or_else(old)
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into())
}

fn shell_path() -> Option<String> {
    const MARK: &str = "skipper-path:";
    let shell = nix::unistd::User::from_uid(nix::unistd::getuid())
        .ok()??
        .shell;
    // `env` prints it the same way for every kind of shell. What a user's shell prints
    // by itself comes before the mark.
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &format!("echo {MARK}; /usr/bin/env")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = output.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let bytes = receiver.recv_timeout(SHELL_PATIENCE);
    let _ = child.kill();
    let _ = child.wait();
    let text = String::from_utf8(bytes.ok()?).ok()?;
    let (_, environment) = text.split_once(MARK)?;
    let path = environment
        .lines()
        .find_map(|line| line.strip_prefix("PATH="))?;
    (!path.is_empty()).then(|| path.to_owned())
}

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("could not read {}", path.display())),
    }
}

fn write(path: &Path, text: &str) -> Result<()> {
    let folder = path.parent().context("the file has no folder")?;
    std::fs::create_dir_all(folder)?;
    let unfinished = path.with_extension("tmp");
    std::fs::write(&unfinished, text)?;
    std::fs::rename(&unfinished, path)
        .with_context(|| format!("could not write {}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn text(path: &Path) -> Result<String> {
    let text = path.to_str().context("the path is not valid text")?;
    Ok(text.to_owned())
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `%` stands for something in a unit file, unless it is doubled.
fn quote_unit(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", text.replace('%', "%%"))
}

fn unquote_unit(text: &str) -> String {
    text.replace("%%", "%")
        .replace("\\\"", "\"")
        .replace("\\\\", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options {
            data_dir: "/home/me/a & b".into(),
            arguments: vec!["--name".into(), "50% \"mine\" $HOME".into()],
        }
    }

    #[test]
    fn a_plist_escapes_what_it_contains() {
        let home = tempfile::tempdir().unwrap();
        let service = Launchd {
            home: home.path().into(),
            options: options(),
        };
        let definition = service.describe(Path::new("/bin/<server>")).unwrap();
        assert!(definition.contains("<string>/bin/&lt;server&gt;</string>"));
        assert!(definition.contains("<string>/home/me/a &amp; b</string>"));
        assert!(definition.contains("<string>50% \"mine\" $HOME</string>"));
    }

    #[test]
    fn a_unit_escapes_what_it_contains() {
        let service = Systemd {
            home: "/home/me".into(),
            options: options(),
        };
        let definition = service.describe(Path::new("/bin/server")).unwrap();
        let command = r#"ExecStart="/bin/server" "--data-dir" "/home/me/a & b" "run" "--name" "50%% \"mine\" $$HOME""#;
        assert!(definition.contains(command), "{definition}");
    }

    #[test]
    fn a_path_survives_being_quoted() {
        let path = r#"/a b:/50%:/"c":/d\e"#;
        let quoted = quote_unit(path);
        assert_eq!(unquote_unit(&quoted[1..quoted.len() - 1]), path);
        assert_eq!(unescape_xml(&escape_xml("/a&b:/<c>")), "/a&b:/<c>");
    }
}
