//! The driver for `skipper-fake-agent`, which plays back what real agents do.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use skipper_protocol::{
    Access, Agent, AgentAbilities, AgentId, Answer, ItemId, Notice, NoticeLevel, RequestContent,
};

use crate::driver::{AgentEvent, Driver, Launch, Start};

/// What the fake agent reads. It writes `AgentEvent`s.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FakeInput {
    Message { id: ItemId, text: String },
    Answer { key: String, answer: Answer },
    Interrupt,
    Continue,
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
                attachments: false,
                edit_waiting: false,
                plan_first: false,
                access: vec![Access::Folder],
            },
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

    fn message(&self, id: &ItemId, text: &str) -> String {
        line(&FakeInput::Message {
            id: id.clone(),
            text: text.to_owned(),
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

    fn interrupt(&self) -> String {
        line(&FakeInput::Interrupt)
    }

    fn recover(&self) -> Option<String> {
        self.steers.then(|| line(&FakeInput::Continue))
    }
}
