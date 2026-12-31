//! Real shells and programs in terminals, looked at the way an app does.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Config;
use alacritty_terminal::vte::ansi::Processor;
use common::*;
use skipper_protocol::*;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Copy)]
struct Size(u16, u16);

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.1.into()
    }
    fn screen_lines(&self) -> usize {
        self.1.into()
    }
    fn columns(&self) -> usize {
        self.0.into()
    }
}

/// An app's view of a terminal.
struct View {
    terminal: TerminalId,
    channel: u32,
    term: Term<VoidListener>,
    parser: Processor,
    /// How much output it has.
    position: Option<u64>,
    resets: u32,
}

impl View {
    fn new(terminal: &TerminalId, channel: u32, Size(columns, rows): Size) -> Self {
        Self {
            terminal: terminal.clone(),
            channel,
            term: Term::new(Config::default(), &Size(columns, rows), VoidListener),
            parser: Processor::new(),
            position: None,
            resets: 0,
        }
    }

    async fn attach(&self, client: &mut Client) {
        client
            .wire
            .send(&ClientMessage::AttachTerminal(AttachTerminal {
                terminal_id: self.terminal.clone(),
                channel: self.channel,
                after: self.position,
            }))
            .await;
    }

    fn take_in(&mut self, app: &mut App) {
        for output in std::mem::take(&mut app.output) {
            if output.channel != self.channel {
                app.output.push(output);
                continue;
            }
            if output.reset {
                self.resets += 1;
                self.parser.advance(&mut self.term, b"\x1bc");
            } else if let Some(position) = self.position {
                assert_eq!(output.position, position, "output is missing or repeated");
            }
            self.parser.advance(&mut self.term, &output.bytes);
            self.position = Some(output.position + output.bytes.len() as u64);
        }
    }

    fn text(&self) -> String {
        let grid = self.term.grid();
        (0..grid.screen_lines())
            .map(|line| {
                let row = &grid[Line(line as i32)];
                let columns = (0..grid.columns()).map(|column| row[Column(column)].c);
                columns.collect::<String>().trim_end().to_owned() + "\n"
            })
            .collect()
    }

    /// Waits until the screen looks right.
    async fn until(&mut self, client: &mut Client, done: impl Fn(&str) -> bool) {
        let looking = async {
            loop {
                self.take_in(&mut client.app);
                if done(&self.text()) {
                    return;
                }
                client.next().await;
            }
        };
        if tokio::time::timeout(PATIENCE, looking).await.is_err() {
            panic!("the screen never looked right:\n{}", self.text());
        }
    }

    async fn write(&self, client: &mut Client, text: &str) {
        let frame = TerminalFrame::Input {
            channel: self.channel,
            bytes: text.into(),
        };
        client.wire.send_raw(Message::binary(frame.encode())).await;
    }
}

async fn open(client: &mut Client, place: TerminalPlace, Size(columns, rows): Size) -> TerminalId {
    let command = Command::OpenTerminal(OpenTerminal {
        place,
        columns,
        rows,
    });
    match client.command(command).await {
        CommandOutcome::TerminalOpened(opened) => opened.terminal_id,
        other => panic!("could not open a terminal: {other:?}"),
    }
}

/// A server with one terminal in its folder, and an app that looks at it.
async fn start() -> (TestServer, TestDevice, Client, View) {
    let server = TestServer::start(0);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let size = Size(80, 24);
    let place = TerminalPlace::Folder(server.folder());
    let terminal = open(&mut client, place, size).await;
    let mut view = View::new(&terminal, 1, size);
    view.attach(&mut client).await;
    // What is typed before the prompt is there shows up in front of it.
    view.until(&mut client, |text| text.contains(['$', '#']))
        .await;
    (server, device, client, view)
}

async fn resize(client: &mut Client, view: &mut View, Size(columns, rows): Size) {
    view.take_in(&mut client.app);
    view.term.resize(Size(columns, rows));
    let command = Command::ResizeTerminal(ResizeTerminal {
        terminal_id: view.terminal.clone(),
        columns,
        rows,
    });
    assert_eq!(client.command(command).await, CommandOutcome::Done);
}

fn state(app: &App, view: &View) -> TerminalState {
    app.terminals[&view.terminal].state.clone()
}

#[tokio::test]
async fn a_shell_runs_in_the_folder_and_knows_its_size() {
    let (server, _, mut client, mut view) = start().await;
    let terminal = client.app.terminals[&view.terminal].clone();
    assert_eq!(terminal.title, "sh");
    assert_eq!(terminal.folder, server.folder());
    assert_eq!(terminal.state, TerminalState::Running);

    view.write(&mut client, "echo \"in $(pwd -P)\"; stty size; tty\r")
        .await;
    let folder = Path::new(&server.folder()).canonicalize().unwrap();
    let folder = format!("in {}\n24 80\n/dev/", folder.display());
    view.until(&mut client, |text| text.contains(&folder)).await;

    resize(&mut client, &mut view, Size(100, 30)).await;
    assert_eq!(client.app.terminals[&view.terminal].columns, 100);
    view.write(&mut client, "stty size\r").await;
    view.until(&mut client, |text| text.contains("\n30 100\n"))
        .await;
    // The shell can be interrupted, so it really is in charge of the terminal.
    view.write(&mut client, "sleep 100; echo not this\r").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    view.write(&mut client, "\x03").await;
    view.write(&mut client, "echo still $((40 + 2))\r").await;
    view.until(&mut client, |text| text.contains("still 42"))
        .await;
    assert_eq!(view.resets, 1);
}

/// The reason all of this exists.
#[tokio::test]
async fn vim_keeps_its_screen_when_the_server_is_replaced_and_the_window_resized() {
    let (mut server, device, mut client, mut view) = start().await;
    let lines: String = (1..=100).map(|number| format!("line {number}\n")).collect();
    std::fs::write(Path::new(&server.folder()).join("notes.txt"), lines).unwrap();
    view.write(&mut client, "echo before vim\r").await;
    view.write(&mut client, "vim -u NONE -N -i NONE notes.txt\r")
        .await;
    view.until(&mut client, |text| {
        text.starts_with("line 1\n") && text.contains("line 23\n")
    })
    .await;
    view.write(&mut client, "50Gzt:set showmode\rA and more")
        .await;
    let edited =
        |text: &str| text.starts_with("line 50 and more\n") && text.contains("-- INSERT --");
    view.until(&mut client, edited).await;
    let seen = view.text();
    let cursor = view.term.grid().cursor.point;

    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(state(&client.app, &view), TerminalState::Running);
    // An app that was started again and knows nothing.
    let mut fresh = View::new(&view.terminal, 7, Size(80, 24));
    fresh.attach(&mut client).await;
    fresh.until(&mut client, |text| text == seen).await;
    assert_eq!(fresh.term.grid().cursor.point, cursor);
    // One that only lost its connection carries on where it was.
    view.attach(&mut client).await;
    fresh.write(&mut client, ", typed later").await;
    let later = |text: &str| text.starts_with("line 50 and more, typed later\n");
    view.until(&mut client, later).await;
    fresh.until(&mut client, later).await;
    assert_eq!((view.resets, fresh.resets), (1, 1));

    resize(&mut client, &mut fresh, Size(60, 10)).await;
    let small = |text: &str| later(text) && text.contains("line 58\n") && text.contains("INSERT");
    fresh.until(&mut client, small).await;
    assert_eq!(fresh.text().lines().count(), 10);

    // The shell's own screen was behind it all the time.
    fresh.write(&mut client, "\x1b:q!\r").await;
    fresh
        .until(&mut client, |text| {
            text.contains("before vim") && !text.contains("line 50")
        })
        .await;
}

#[tokio::test]
async fn the_last_screen_stays_after_the_shell_ends() {
    let (mut server, device, mut client, mut view) = start().await;
    view.write(&mut client, "echo some result; exit 3\r").await;
    client.until(|app| !app.detached.is_empty()).await;
    assert_eq!(client.app.detached[0].reason, DetachReason::Ended);
    let ended = TerminalState::Exited(TerminalExit { code: Some(3) });
    client.until(|app| state(app, &view) == ended).await;
    view.take_in(&mut client.app);
    assert!(view.text().contains("\nsome result\n"));

    // Also for someone who comes later, and to another server.
    server.restart();
    let mut client = server.connect(&device, App::default()).await;
    assert_eq!(state(&client.app, &view), ended);
    let mut late = View::new(&view.terminal, 1, Size(80, 24));
    late.attach(&mut client).await;
    late.until(&mut client, |text| text.contains("\nsome result\n"))
        .await;
    client.until(|app| !app.detached.is_empty()).await;

    let files = folder_of(&server, &view.terminal);
    assert!(files.exists());
    let close = || {
        Command::CloseTerminal(CloseTerminal {
            terminal_id: view.terminal.clone(),
        })
    };
    assert_eq!(client.command(close()).await, CommandOutcome::Done);
    assert_eq!(state(&client.app, &view), TerminalState::Closed);
    assert!(matches!(
        client.command(close()).await,
        CommandOutcome::Failed(_)
    ));
    gone(&files).await;
    let client = server.connect(&device, App::default()).await;
    assert!(client.app.terminals.is_empty());
}

/// Named after the end of the id.
fn folder_of(server: &TestServer, terminal: &TerminalId) -> PathBuf {
    let terminals = server.data_dir().join("terminals");
    terminals.join(&terminal.0[terminal.0.len() - 10..])
}

async fn gone(files: &Path) {
    for _ in 0..1000 {
        if !files.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{} is still there", files.display());
}

fn is_running(process: &str) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", process])
        .output()
        .unwrap();
    let state = String::from_utf8(output.stdout).unwrap();
    !state.trim().is_empty() && !state.starts_with('Z')
}

/// Also what refuses to end politely, and when the server is killed halfway.
#[tokio::test]
async fn closing_a_terminal_ends_all_that_runs_in_it() {
    let (mut server, device, mut client, mut view) = start().await;
    view.write(
        &mut client,
        "(trap '' HUP; echo \"one=$(sh -c 'echo $PPID')=\"; sleep 1000; sleep 1000) &\r",
    )
    .await;
    view.write(&mut client, "echo \"two=$$=\"; sleep 1000\r")
        .await;
    // The first is what was typed, and the second is what came out.
    let number = |text: &str, name: &str| {
        text.split(&format!("{name}="))
            .filter_map(|rest| rest.split_once('=')?.0.parse::<u32>().ok())
            .map(|number| number.to_string())
            .next()
    };
    view.until(&mut client, |text| {
        number(text, "one").is_some() && number(text, "two").is_some()
    })
    .await;
    let stubborn = number(&view.text(), "one").unwrap();
    let shell = number(&view.text(), "two").unwrap();
    assert!(is_running(&shell) && is_running(&stubborn));

    let close = Command::CloseTerminal(CloseTerminal {
        terminal_id: view.terminal.clone(),
    });
    assert_eq!(client.command(close).await, CommandOutcome::Done);
    server.kill();
    server.restart();
    let client = server.connect(&device, App::default()).await;
    assert!(client.app.terminals.is_empty());
    gone(&folder_of(&server, &view.terminal)).await;
    assert!(!is_running(&shell) && !is_running(&stubborn));
}

#[tokio::test]
async fn a_terminal_whose_holder_is_gone_is_lost() {
    let (mut server, device, mut client, mut view) = start().await;
    view.write(&mut client, "echo \"holder=$PPID=\"\r").await;
    view.until(&mut client, |text| text.contains("\nholder="))
        .await;
    let text = view.text();
    let holder = text.split("\nholder=").nth(1).unwrap();
    let holder = holder.split_once('=').unwrap().0;
    // As when the machine is restarted.
    server.kill();
    let killed = std::process::Command::new("kill")
        .args(["-9", holder])
        .status();
    assert!(killed.unwrap().success());

    server.restart();
    let mut client = server.connect(&device, App::default()).await;
    client
        .until(|app| state(app, &view) == TerminalState::Lost)
        .await;
    view.attach(&mut client).await;
    client.until(|app| !app.detached.is_empty()).await;
    assert_eq!(client.app.detached[0].reason, DetachReason::Ended);
}

#[tokio::test]
async fn channels_can_be_used_again_and_wrong_ones_do_no_harm() {
    let (_server, _, mut client, mut view) = start().await;
    view.write(&mut client, "echo first\r").await;
    view.until(&mut client, |text| text.contains("\nfirst\n"))
        .await;
    // The channel is taken.
    view.attach(&mut client).await;
    client.until(|app| app.detached.len() == 1).await;
    assert_eq!(client.app.detached[0].reason, DetachReason::Unsupported);
    let missing = View::new(&TerminalId("no such terminal".into()), 2, Size(80, 24));
    missing.attach(&mut client).await;
    client.until(|app| app.detached.len() == 2).await;
    assert_eq!(client.app.detached[1].reason, DetachReason::NotFound);
    missing.write(&mut client, "echo to nobody\r").await;

    view.write(&mut client, "echo second\r").await;
    client
        .wire
        .send(&ClientMessage::DetachTerminal(DetachTerminal {
            channel: 1,
        }))
        .await;
    client.until(|app| app.detached.len() == 3).await;
    assert_eq!(client.app.detached[2].reason, DetachReason::Requested);
    view.take_in(&mut client.app);
    view.attach(&mut client).await;
    view.until(&mut client, |text| text.contains("\nsecond\n"))
        .await;
    assert_eq!(view.resets, 1);
}

#[tokio::test]
async fn much_output_and_much_input_arrive_whole() {
    let (_server, _, mut client, mut view) = start().await;
    // More than is kept, while the app is slow to read.
    view.write(&mut client, "seq 1 400000; echo done $((1 + 1))\r")
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    view.until(&mut client, |text| {
        text.contains("\n399999\n400000\ndone 2\n")
    })
    .await;

    let lines: String = (0..5000).map(|number| format!("{number:09}\n")).collect();
    view.write(
        &mut client,
        "stty -echo; cat > pasted; echo got $((1 + 1))\r",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    view.write(&mut client, &lines).await;
    view.write(&mut client, "\x04").await;
    view.until(&mut client, |text| text.contains("got 2\n"))
        .await;
    let folder = &client.app.terminals[&view.terminal].folder;
    let pasted = std::fs::read_to_string(Path::new(folder).join("pasted")).unwrap();
    assert!(pasted == lines, "{} of {}", pasted.len(), lines.len());
}

#[tokio::test]
async fn programs_set_the_title_and_get_answers() {
    let (_server, _, mut client, mut view) = start().await;
    let start = client.app.cursor.as_ref().unwrap().seq;
    // One command, because macOS loses commands when many are typed ahead of the shell.
    let titles = "for n in $(seq 0 49); do printf '\\033]0;step %d\\007' $n; done\r";
    view.write(&mut client, titles).await;
    client
        .until(|app| app.terminals[&view.terminal].title == "step 49")
        .await;
    let events = client.app.cursor.as_ref().unwrap().seq - start;
    assert!(events < 10, "{events} events for one title");

    // Nobody has to look at the terminal for this, and nobody answers twice.
    view.write(
        &mut client,
        "clear; stty raw -echo; printf '\\033[6n'; \
         answer=$(dd bs=1 count=6 2>/dev/null | od -An -c); stty sane; echo \"[$answer]\"\r",
    )
    .await;
    view.until(&mut client, |text| {
        text.contains("[") && text.contains("033   [   1   ;   1   R")
    })
    .await;
}

#[tokio::test]
async fn a_large_paste_arrives_whole() {
    let (server, _, mut client, mut view) = start().await;
    let text: String = (0..20_000).map(|number| format!("{number}\n")).collect();
    let command = format!(
        "clear; stty raw -echo; echo rea''dy; head -c {} > pasted; stty sane; echo do''ne\r",
        text.len()
    );
    view.write(&mut client, &command).await;
    view.until(&mut client, |text| text.contains("ready")).await;
    view.write(&mut client, &text).await;
    view.until(&mut client, |text| text.contains("done")).await;
    let pasted = std::fs::read_to_string(Path::new(&server.folder()).join("pasted")).unwrap();
    assert!(pasted == text, "{} of {} bytes", pasted.len(), text.len());
}

#[tokio::test]
async fn a_terminal_opens_where_a_project_works() {
    let server = TestServer::start(0);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (project, chat) = client.create_project("fake", Vec::new()).await;
    let size = Size(80, 24);
    let terminal = open(&mut client, TerminalPlace::Project(project.clone()), size).await;
    let terminal = client.app.terminals[&terminal].clone();
    let folder = client.app.chats[&chat].folder.clone();
    assert_eq!(terminal.folder, folder);
    assert_eq!(terminal.project_id, Some(project.clone()));
    let terminal = open(&mut client, TerminalPlace::Folder(folder), size).await;
    assert_eq!(client.app.terminals[&terminal].project_id, Some(project));

    for (place, reason) in [
        (
            TerminalPlace::Folder("/no such folder".into()),
            FailureReason::Invalid,
        ),
        (TerminalPlace::Folder("here".into()), FailureReason::Invalid),
        (
            TerminalPlace::Project(ProjectId("1".into())),
            FailureReason::NotFound,
        ),
        (
            TerminalPlace::Worktree(WorktreeId("1".into())),
            FailureReason::NotFound,
        ),
    ] {
        let command = Command::OpenTerminal(OpenTerminal {
            place,
            columns: 80,
            rows: 24,
        });
        let CommandOutcome::Failed(failure) = client.command(command).await else {
            panic!("it opened");
        };
        assert_eq!(failure.reason, reason);
    }
}

#[tokio::test]
async fn shows_the_web_pages_that_run_in_a_terminal() {
    let server = TestServer::start(0);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (project, _) = client.create_project("fake", Vec::new()).await;
    let size = Size(80, 24);
    let place = TerminalPlace::Project(project.clone());
    let terminal = open(&mut client, place, size).await;
    let view = View::new(&terminal, 1, size);
    view.attach(&mut client).await;
    // `python3 -m http.server` first asks for the machine's name, which can be slow
    // on a Mac.
    let start = "python3 -c 'import http.server as h, socketserver as s; \
                 s.TCPServer((\"127.0.0.1\", 0), h.SimpleHTTPRequestHandler).serve_forever()'\r";
    view.write(&mut client, start).await;
    client.until(|app| !app.web_pages.is_empty()).await;
    let page = client.app.web_pages.values().next().unwrap().clone();
    assert_eq!(page.terminal_id.as_ref(), Some(&terminal));
    assert_eq!(page.project_id, Some(project.clone()));
    assert_eq!(page.chat_id, None);
    assert!(page.only_local && page.open);

    // The terminal stays open when its program is stopped.
    view.write(&mut client, "\u{3}").await;
    client.until(|app| app.web_pages.is_empty()).await;

    view.write(&mut client, start).await;
    client.until(|app| !app.web_pages.is_empty()).await;
    let command = Command::CloseTerminal(CloseTerminal {
        terminal_id: terminal,
    });
    assert_eq!(client.command(command).await, CommandOutcome::Done);
    client.until(|app| app.web_pages.is_empty()).await;
}
