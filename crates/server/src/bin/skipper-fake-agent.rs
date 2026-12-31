//! An agent without a model, for tests and for developing the apps.
//!
//! The words in a message decide what it does:
//!
//! - `count N` counts to N, one number at a time.
//! - `permission` asks before it runs a tool. `subagent` does so from a subagent.
//! - `push` asks before it pushes to the main branch of `example/website`.
//! - `question` asks a question.
//! - `shell` leaves a shell running, and starts a turn by itself when that ends.
//! - `website` starts a small web page, and keeps it until the agent ends.
//! - `crash` dies in the middle of the turn, and `crash twice` does so again after it
//!   was started anew.
//!
//! It says how many messages it remembers, which shows whether a conversation was
//! really continued. `SKIPPER_FAKE_DELAY_MS` sets the pause between steps.

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use clap::Parser;
use serde::{Deserialize, Serialize};
use skipper_protocol::{
    AgentCommand, AgentOptions, Answer, BackgroundShell, ContextUsage, ItemContent, ItemId, Model,
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, Questions,
    RequestContent, Subagent, ToolCall, ToolKind, ToolStatus, TurnEndReason, TurnStart, WorkStatus,
};
use skipper_server::asks_first::{Act, ActKind};
use skipper_server::driver::AgentEvent;
use skipper_server::fake_driver::FakeInput;

#[derive(Parser)]
struct Arguments {
    /// Take in messages during a turn, and wait for `continue` after being cut off.
    #[arg(long)]
    steers: bool,
    #[arg(long)]
    resume: Option<String>,
    /// Say whether the message on the input allows something: only with "from now on".
    #[arg(long)]
    judge: Option<String>,
}

/// What survives the process, like a real agent's saved conversation.
#[derive(Default, Serialize, Deserialize)]
struct Memory {
    messages: Vec<String>,
    /// The message of a turn that has not ended.
    unfinished: Option<String>,
    crashes: u32,
}

enum Stop {
    Interrupted,
    /// The server closed the input.
    Closed,
}

fn offer() {
    let model = |id: &str, name: &str, levels: &[&str]| Model {
        id: id.into(),
        name: name.into(),
        description: None,
        effort_levels: levels.iter().map(|level| (*level).to_owned()).collect(),
        default_effort: None,
        is_default: id == "small",
        supports_fast: id == "large",
    };
    let options = AgentOptions {
        models: vec![
            model("small", "Small", &[]),
            model("large", "Large", &["low", "high"]),
        ],
        commands: vec![AgentCommand {
            name: "count".into(),
            description: "Counts up to a number".into(),
            argument_hint: Some("<number>".into()),
        }],
    };
    println!("{}", serde_json::to_string(&options).unwrap_or_default());
}

struct Agent {
    steers: bool,
    input: Receiver<FakeInput>,
    delay: Duration,
    memory: Memory,
    memory_file: PathBuf,
    queue: VecDeque<(ItemId, String)>,
    shell: Option<String>,
    keys: u32,
    /// What the next question is about, if the user can allow that for good.
    acts: Vec<Act>,
}

fn main() {
    let arguments = Arguments::parse();
    if arguments.judge.is_some() {
        let message = std::io::read_to_string(std::io::stdin()).unwrap_or_default();
        let is_clear = message.to_lowercase().contains("from now on");
        let decided = if is_clear { "yes" } else { "no" };
        println!("ACTION: same\nWHEN: lasting\nWHERE: everywhere\nLIMIT: none\nDECIDED: {decided}");
        return;
    }
    let delay = std::env::var("SKIPPER_FAKE_DELAY_MS")
        .ok()
        .and_then(|delay| delay.parse().ok())
        .unwrap_or(100);
    let resumed = arguments.resume.is_some();
    let id = arguments
        .resume
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let memory_file = std::env::temp_dir().join(format!("skipper-fake-agent-{id}.json"));
    let memory = std::fs::read(&memory_file)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default();

    let (sender, input) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str(&line)
                && sender.send(message).is_err()
            {
                break;
            }
        }
    });
    let mut agent = Agent {
        steers: arguments.steers,
        input,
        delay: Duration::from_millis(delay),
        memory,
        memory_file,
        queue: VecDeque::new(),
        shell: None,
        keys: 0,
        acts: Vec::new(),
    };
    say(&AgentEvent::Conversation { resume_id: id });
    if resumed && !agent.steers {
        let _ = agent.recover("");
    }
    while agent.next_turn().is_ok() {}
}

fn say(event: &AgentEvent) {
    let mut out = std::io::stdout().lock();
    // Nobody is left to tell if this fails.
    let _ = serde_json::to_writer(&mut out, event);
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn serve_website() {
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
        return;
    };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = std::io::Read::read(&mut stream, &mut [0; 4096]);
            let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<h1>Hello</h1>";
            let _ = stream.write_all(page.as_bytes());
        }
    });
}

impl Agent {
    fn save(&self) {
        if let Ok(json) = serde_json::to_vec(&self.memory) {
            let _ = std::fs::write(&self.memory_file, json);
        }
    }

    fn key(&mut self) -> String {
        self.keys += 1;
        self.keys.to_string()
    }

    fn next_turn(&mut self) -> Result<(), Stop> {
        if let Some((id, text)) = self.queue.pop_front() {
            self.memory.unfinished = Some(text.clone());
            self.turn(TurnStart::Message, |agent| {
                agent.take(id, text.clone());
                agent.work(&text)
            });
            return Ok(());
        }
        if let Some(key) = self.shell.take() {
            // The shell ends while the agent has nothing else to do.
            self.pause(5)?;
            self.shell_item(&key, WorkStatus::Succeeded);
            self.turn(TurnStart::Agent, |agent| {
                agent.speak(&["The background ", "shell finished."])
            });
            return Ok(());
        }
        match self.input.recv().map_err(|_| Stop::Closed)? {
            FakeInput::Message { id, text } => self.queue.push_back((id, text)),
            FakeInput::Continue { text } => return self.recover(&text),
            FakeInput::Options => offer(),
            FakeInput::TakeBack { id } => self.give_back(id),
            FakeInput::Answer { .. } | FakeInput::Interrupt => {}
        }
        Ok(())
    }

    fn recover(&mut self, told: &str) -> Result<(), Stop> {
        if let Some(text) = self.memory.unfinished.clone() {
            self.turn(TurnStart::Recovery, |agent| {
                agent.speak(&["Continuing after I was cut off. "])?;
                agent.work(&text)
            });
        } else if told.starts_with("(From Skipper:") {
            // Another agent was cut off here.
            self.turn(TurnStart::Recovery, |agent| {
                agent.speak(&["Taking over. ", told])
            });
        }
        Ok(())
    }

    fn turn(&mut self, by: TurnStart, work: impl FnOnce(&mut Self) -> Result<(), Stop>) {
        say(&AgentEvent::TurnStarted { by });
        let reason = match work(self) {
            Ok(()) => TurnEndReason::Finished,
            Err(Stop::Interrupted) => TurnEndReason::Interrupted,
            Err(Stop::Closed) => std::process::exit(0),
        };
        self.memory.unfinished = None;
        self.memory.crashes = 0;
        self.save();
        say(&AgentEvent::Context {
            usage: ContextUsage {
                used_tokens: 1000 * self.memory.messages.len() as u64,
                size_tokens: 200_000,
                cost: None,
            },
        });
        say(&AgentEvent::TurnEnded {
            reason,
            message: None,
        });
    }

    fn take(&mut self, id: ItemId, text: String) {
        say(&AgentEvent::MessageTaken { id });
        self.memory.messages.push(text);
        self.save();
    }

    fn give_back(&mut self, id: ItemId) {
        let place = self.queue.iter().position(|(queued, _)| *queued == id);
        say(&match place {
            Some(place) => {
                self.queue.remove(place);
                AgentEvent::MessageReturned { id }
            }
            None => AgentEvent::MessageKept { id },
        });
    }

    /// Handles input during a turn. Returns an answer if one came.
    fn during_turn(&mut self, input: FakeInput) -> Result<Option<(String, Answer)>, Stop> {
        match input {
            FakeInput::Message { id, text } if self.steers => self.take(id, text),
            FakeInput::Message { id, text } => self.queue.push_back((id, text)),
            FakeInput::Options => offer(),
            FakeInput::TakeBack { id } => self.give_back(id),
            FakeInput::Interrupt => return Err(Stop::Interrupted),
            FakeInput::Answer { key, answer } => return Ok(Some((key, answer))),
            FakeInput::Continue { .. } => {}
        }
        Ok(None)
    }

    fn pause(&mut self, steps: u32) -> Result<(), Stop> {
        for _ in 0..steps {
            match self.input.recv_timeout(self.delay) {
                Ok(input) => {
                    self.during_turn(input)?;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(Stop::Closed),
            }
        }
        Ok(())
    }

    fn speak(&mut self, parts: &[&str]) -> Result<(), Stop> {
        let key = self.key();
        for part in parts {
            say(&AgentEvent::Text {
                key: key.clone(),
                parent: None,
                thought: false,
                text: (*part).to_owned(),
            });
            self.pause(1)?;
        }
        say(&AgentEvent::TextDone { key });
        Ok(())
    }

    fn ask(
        &mut self,
        parent: Option<String>,
        tool_call: Option<String>,
        content: RequestContent,
    ) -> Result<Answer, Stop> {
        let key = self.key();
        say(&AgentEvent::Asked {
            key: key.clone(),
            parent,
            tool_call,
            content,
            acts: std::mem::take(&mut self.acts),
        });
        loop {
            let input = self.input.recv().map_err(|_| Stop::Closed)?;
            match self.during_turn(input)? {
                Some((answered, answer)) if answered == key => return Ok(answer),
                _ => {}
            }
        }
    }

    fn work(&mut self, text: &str) -> Result<(), Stop> {
        let mut text = text;
        if text.starts_with("(From Skipper:")
            && let Some((news, message)) = text.rsplit_once(")\n\n")
        {
            self.speak(&[news, ")"])?;
            // What it says about others is nothing to do.
            text = message;
        }
        let has = |word: &str| text.split_whitespace().any(|part| part == word);
        if has("crash") && self.memory.crashes < if has("twice") { 2 } else { 1 } {
            self.memory.crashes += 1;
            self.save();
            let key = self.key();
            say(&AgentEvent::Text {
                key,
                parent: None,
                thought: false,
                text: "About to".into(),
            });
            eprintln!("the fake agent was told to crash");
            std::process::exit(1);
        }
        if let Some(count) = text
            .split_whitespace()
            .skip_while(|word| *word != "count")
            .nth(1)
            .and_then(|count| count.parse::<u32>().ok())
        {
            let numbers: Vec<String> = (1..=count).map(|number| format!("{number} ")).collect();
            let numbers: Vec<&str> = numbers.iter().map(String::as_str).collect();
            self.speak(&numbers)?;
        }
        if has("permission") {
            self.use_tool(None)?;
        }
        let act = match () {
            () if has("push") => Some((ActKind::PushToDefaultBranch, None)),
            () if has("land") => Some((ActKind::Merge, Some("12".to_owned()))),
            () => None,
        };
        if let Some((kind, pull_request)) = act {
            self.acts = vec![Act {
                kind,
                repository: Some("example/website".into()),
                pull_request,
                always_asks: false,
            }];
            self.use_tool(None)?;
        }
        if has("subagent") {
            self.use_subagent()?;
        }
        if has("question") {
            self.ask_question()?;
        }
        if has("website") {
            serve_website();
        }
        if has("shell") && self.shell.is_none() {
            let key = self.key();
            self.shell_item(&key, WorkStatus::Running);
            say(&AgentEvent::ShellOutput {
                key: key.clone(),
                text: "working\n".into(),
            });
            self.shell = Some(key);
        }
        let count = self.memory.messages.len();
        self.speak(&["Done. ", &format!("I remember {count} messages.")])
    }

    fn use_tool(&mut self, parent: Option<String>) -> Result<(), Stop> {
        let key = self.key();
        let tool = |status| AgentEvent::Item {
            key: key.clone(),
            parent: parent.clone(),
            content: ItemContent::ToolCall(ToolCall {
                name: Some("Bash".into()),
                title: "Run the tests".into(),
                kind: ToolKind::Execute,
                status,
                content: Vec::new(),
                locations: Vec::new(),
                input_json: Some(r#"{"command":"npm test"}"#.into()),
                output_json: None,
            }),
        };
        say(&tool(ToolStatus::Pending));
        let option = |id: &str, label: &str, kind| PermissionOption {
            lasting: None,
            id: id.into(),
            label: label.into(),
            kind,
        };
        let permission = RequestContent::Permission(Permission {
            title: "Run npm test".into(),
            options: vec![
                option("yes", "Allow", PermissionKind::AllowOnce),
                option("no", "Reject", PermissionKind::RejectOnce),
            ],
        });
        let answer = self.ask(parent.clone(), Some(key.clone()), permission)?;
        let allowed =
            matches!(answer, Answer::Permission(permission) if permission.option_id != "no");
        if allowed {
            say(&tool(ToolStatus::Running));
            self.pause(2)?;
            say(&tool(ToolStatus::Succeeded));
        } else {
            say(&tool(ToolStatus::Failed));
        }
        self.speak(&[if allowed {
            "You allowed it."
        } else {
            "You rejected it."
        }])
    }

    fn use_subagent(&mut self) -> Result<(), Stop> {
        let key = self.key();
        let subagent = |status| AgentEvent::Item {
            key: key.clone(),
            parent: None,
            content: ItemContent::Subagent(Subagent {
                title: "Check the tests".into(),
                status,
            }),
        };
        say(&subagent(WorkStatus::Running));
        self.use_tool(Some(key.clone()))?;
        say(&subagent(WorkStatus::Succeeded));
        Ok(())
    }

    fn ask_question(&mut self) -> Result<(), Stop> {
        let option = |id: &str, label: &str| QuestionOption {
            id: id.into(),
            label: label.into(),
            description: None,
        };
        let questions = RequestContent::Questions(Questions {
            questions: vec![Question {
                id: "colour".into(),
                text: "Which colour should the button have?".into(),
                options: vec![option("blue", "Blue"), option("green", "Green")],
                allows_several: false,
                allows_text: true,
            }],
        });
        let answer = self.ask(None, None, questions)?;
        let picked = match answer {
            Answer::Questions(answer) => answer
                .answers
                .into_iter()
                .flat_map(|answer| answer.option_ids.into_iter().chain(answer.text))
                .collect::<Vec<_>>()
                .join(", "),
            Answer::Permission(_) | Answer::Plan(_) => String::new(),
        };
        self.speak(&["You picked ", &picked, "."])
    }

    fn shell_item(&self, key: &str, status: WorkStatus) {
        let ended = status != WorkStatus::Running;
        say(&AgentEvent::Item {
            key: key.to_owned(),
            parent: None,
            content: ItemContent::Shell(BackgroundShell {
                command: "npm run build".into(),
                status,
                output: if ended {
                    "working\ndone\n".into()
                } else {
                    String::new()
                },
                exit_code: ended.then_some(0),
            }),
        });
    }
}
