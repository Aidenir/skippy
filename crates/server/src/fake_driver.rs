//! The driver for `skipper-fake-agent`, which plays back what real agents do.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, AgentOptions, Answer, ChatSettings, ItemId, Notice,
    NoticeLevel, RequestContent,
};

use crate::driver::{AgentEvent, AskOptions, Driver, Judge, Launch, Message, Start};

/// What the fake agent reads. It writes `AgentEvent`s.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FakeInput {
    Message { id: ItemId, text: String },
    Answer { key: String, answer: Answer },
    Options,
    TakeBack { id: ItemId },
    Interrupt,
    Continue { text: String },
}

pub struct FakeDriver {
    pub program: String,
    /// Takes in messages during a turn, and waits to be told to continue after it was
    /// cut off, like Codex. Otherwise it does what Claude does.
    pub steers: bool,
}

fn line(input: &FakeInput) -> String {
    serde_json::to_string(input).unwrap_or_default() + "\n"
}

impl Driver for FakeDriver {
    fn agent(&self) -> Agent {
        let (id, name) = if self.steers {
            ("fake-steering", "Fake agent (steering)")
        } else {
            ("fake", "Fake agent")
        };
        Agent {
            id: AgentId(id.into()),
            name: name.into(),
            abilities: AgentAbilities {
                interrupt: true,
                steer: self.steers,
                resume: true,
                attachments: true,
                edit_waiting: true,
                plan_first: false,
            },
            version: None,
        }
    }

    fn launch(&self, start: &Start) -> Launch {
        let mut arguments = Vec::new();
        if self.steers {
            arguments.push("--steers".to_owned());
        }
        if let Some(resume) = &start.resume {
            arguments.extend(["--resume".to_owned(), resume.clone()]);
        }
        Launch {
            program: self.program.clone(),
            arguments,
            environment: BTreeMap::new(),
            without: Vec::new(),
            folder: start.folder.clone(),
        }
    }

    fn read(&self, _state: &mut Value, line: &str) -> Vec<AgentEvent> {
        match serde_json::from_str(line) {
            Ok(event) => vec![event],
            Err(_) => vec![AgentEvent::Item {
                key: uuid::Uuid::new_v4().to_string(),
                parent: None,
                content: skipper_protocol::ItemContent::Notice(Notice {
                    level: NoticeLevel::Warning,
                    text: "The agent sent something Skipper cannot read.".into(),
                }),
            }],
        }
    }

    fn message(&self, _state: &Value, message: &Message) -> String {
        let mut text = message.text.to_owned();
        for file in &message.files {
            text.push_str(&format!(" [{}]", file.attachment.name));
        }
        line(&FakeInput::Message {
            id: message.id.clone(),
            text,
        })
    }

    fn answer(
        &self,
        _state: &Value,
        key: &str,
        _content: &RequestContent,
        answer: &Answer,
    ) -> String {
        line(&FakeInput::Answer {
            key: key.to_owned(),
            answer: answer.clone(),
        })
    }

    fn ask_options(&self) -> Option<AskOptions> {
        Some(AskOptions {
            launch: self.launch(&Start::default()),
            input: line(&FakeInput::Options),
        })
    }

    fn judge(&self, instructions: &str, message: &str) -> Option<Judge> {
        let mut launch = self.launch(&Start::default());
        launch.arguments.push(format!("--judge={instructions}"));
        Some(Judge {
            launch,
            input: message.to_owned(),
        })
    }

    fn read_options(&self, _heard: &mut Value, line: &str) -> Option<AgentOptions> {
        serde_json::from_str(line).ok()
    }

    fn take_back(&self, _state: &Value, id: &ItemId) -> Option<String> {
        Some(line(&FakeInput::TakeBack { id: id.clone() }))
    }

    fn interrupt(&self, _state: &Value) -> String {
        line(&FakeInput::Interrupt)
    }

    fn recover(&self, _state: &Value, text: &str, _settings: &ChatSettings) -> Option<String> {
        let text = text.to_owned();
        self.steers.then(|| line(&FakeInput::Continue { text }))
    }
}
