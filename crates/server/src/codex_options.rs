//! What Codex offers, and what a chat chose from it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use skipper_protocol::{AgentCommand, AgentOptions, ChatSettings, Model};

/// The tier for turns that are not fast.
const USUAL_TIER: &str = "default";
/// What Codex calls the tier that users know as fast.
const FAST: &str = "Fast";

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn fast_tier(model: &Value) -> Option<String> {
    let mut tiers = list(&model["serviceTiers"]);
    text(&tiers.find(|tier| tier["name"] == FAST)?["id"])
}

pub fn models(answer: &Value) -> Vec<Model> {
    let models = list(&answer["data"]).filter(|model| model["hidden"] != true);
    let models = models.filter_map(|model| {
        let id = text(&model["model"])?;
        let levels = list(&model["supportedReasoningEfforts"]);
        Some(Model {
            name: text(&model["displayName"]).unwrap_or_else(|| id.clone()),
            description: text(&model["description"]),
            effort_levels: levels
                .filter_map(|level| text(&level["reasoningEffort"]))
                .collect(),
            default_effort: text(&model["defaultReasoningEffort"]),
            is_default: model["isDefault"] == true,
            supports_fast: fast_tier(model).is_some(),
            id,
        })
    });
    models.collect()
}

fn skills(answer: &Value) -> impl Iterator<Item = &Value> {
    let skills = list(&answer["data"]).flat_map(|folder| list(&folder["skills"]));
    skills.filter(|skill| skill["enabled"] != false)
}

pub fn commands(answer: &Value) -> Vec<AgentCommand> {
    let commands = skills(answer).filter_map(|skill| {
        let short = [
            &skill["interface"]["shortDescription"],
            &skill["shortDescription"],
        ];
        let short = short.into_iter().find_map(text);
        Some(AgentCommand {
            name: text(&skill["name"])?,
            description: short
                .or_else(|| text(&skill["description"]))
                .unwrap_or_default(),
            argument_hint: None,
        })
    });
    commands.collect()
}

/// The two answers that `AgentOptions` is made of, which come apart.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Heard {
    pub models: Option<Value>,
    pub skills: Option<Value>,
}

impl Heard {
    pub fn options(&self) -> Option<AgentOptions> {
        Some(AgentOptions {
            models: models(self.models.as_ref()?),
            commands: commands(self.skills.as_ref()?),
        })
    }
}

/// What a running Codex has to be told when a chat goes back to a default. Codex itself
/// only remembers what it was told last.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Offers {
    /// What the user's own settings and Codex choose together.
    model: Option<String>,
    effort: Option<String>,
    models: BTreeMap<String, Offer>,
    /// Where each skill is, by name.
    skills: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Offer {
    is_default: bool,
    effort: Option<String>,
    fast_tier: Option<String>,
}

impl Offers {
    /// What a new conversation begins with is what the user is used to.
    pub fn began_with(&mut self, answer: &Value) {
        self.model = text(&answer["model"]);
        self.effort = text(&answer["reasoningEffort"]);
    }

    pub fn hear_settings(&mut self, settings: &Value) {
        self.model = self.model.take().or_else(|| text(&settings["model"]));
        let effort = &settings["model_reasoning_effort"];
        self.effort = self.effort.take().or_else(|| text(effort));
    }

    pub fn hear_models(&mut self, answer: &Value) {
        for model in list(&answer["data"]) {
            let offer = Offer {
                is_default: model["isDefault"] == true,
                effort: text(&model["defaultReasoningEffort"]),
                fast_tier: fast_tier(model),
            };
            self.models
                .extend(text(&model["model"]).map(|id| (id, offer)));
        }
    }

    pub fn hear_skills(&mut self, answer: &Value) {
        let known = |skill: &Value| Some((text(&skill["name"])?, text(&skill["path"])?));
        self.skills = skills(answer).filter_map(known).collect();
    }

    fn usual_model(&self) -> Option<&str> {
        let default = || self.models.iter().find(|(_, offer)| offer.is_default);
        let own = self.model.as_deref();
        own.or_else(|| default().map(|(id, _)| id.as_str()))
    }

    /// The part of a new turn that says how to work in it.
    pub fn turn(&self, settings: &ChatSettings) -> Map<String, Value> {
        let model = settings.model.as_deref().or_else(|| self.usual_model());
        let offer = model.and_then(|model| self.models.get(model));
        let is_usual = model == self.usual_model();
        let own = self.effort.clone().filter(|_| is_usual);
        let effort = settings.effort.clone().or(own);
        let effort = effort.or_else(|| offer?.effort.clone());
        // Fast turns use up the plan sooner, so the user's own Codex settings do not count.
        let fast = offer.and_then(|offer| offer.fast_tier.clone());
        let tier = fast.filter(|_| settings.fast);

        let mut turn = Map::new();
        turn.extend(model.map(|model| ("model".to_owned(), json!(model))));
        turn.extend(effort.map(|effort| ("effort".to_owned(), json!(effort))));
        let tier = tier.unwrap_or_else(|| USUAL_TIER.to_owned());
        turn.insert("serviceTierForTurn".to_owned(), tier.into());
        turn
    }

    /// The skill that a message starts with, its folder and the rest of the message.
    pub fn skill<'a>(&self, message: &'a str) -> Option<(&'a str, &str, &'a str)> {
        let words = message.strip_prefix('/')?;
        let end = words.find(char::is_whitespace).unwrap_or(words.len());
        let (name, rest) = words.split_at(end);
        Some((name, self.skills.get(name)?, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offers() -> Offers {
        let mut offers = Offers::default();
        offers.hear_models(&json!({ "data": [
            {
                "model": "big", "isDefault": true, "defaultReasoningEffort": "low",
                "serviceTiers": [{ "id": "priority", "name": "Fast" }],
            },
            { "model": "small", "defaultReasoningEffort": "medium", "serviceTiers": [] },
        ]}));
        offers
    }

    fn turn(offers: &Offers, model: Option<&str>, effort: Option<&str>, fast: bool) -> Value {
        let settings = ChatSettings {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            fast,
            ..ChatSettings::default()
        };
        Value::Object(offers.turn(&settings))
    }

    fn expected(model: &str, effort: &str, tier: &str) -> Value {
        json!({ "model": model, "effort": effort, "serviceTierForTurn": tier })
    }

    #[test]
    fn every_turn_says_what_the_chat_chose_or_the_default() {
        let mut offers = offers();
        assert_eq!(
            turn(&offers, None, None, false),
            expected("big", "low", "default")
        );
        assert_eq!(
            turn(&offers, None, None, true),
            expected("big", "low", "priority")
        );
        let small = turn(&offers, Some("small"), None, true);
        assert_eq!(small, expected("small", "medium", "default"));

        // The user's own settings are the default, but not for other models.
        offers.hear_settings(&json!({ "model": "big", "model_reasoning_effort": "high" }));
        assert_eq!(
            turn(&offers, None, None, false),
            expected("big", "high", "default")
        );
        let small = turn(&offers, Some("small"), None, false);
        assert_eq!(small, expected("small", "medium", "default"));
        let chosen = turn(&offers, Some("small"), Some("max"), false);
        assert_eq!(chosen, expected("small", "max", "default"));
    }

    #[test]
    fn nothing_is_made_up_when_codex_did_not_say_what_it_offers() {
        let turn = turn(&Offers::default(), None, None, true);
        assert_eq!(turn, json!({ "serviceTierForTurn": "default" }));
    }

    #[test]
    fn only_a_known_skill_is_a_command() {
        let mut offers = offers();
        offers.hear_skills(&json!({ "data": [{ "skills": [
            { "name": "review", "path": "/skills/review", "enabled": true },
            { "name": "off", "path": "/skills/off", "enabled": false },
        ]}]}));
        let found = offers.skill("/review the last change");
        assert_eq!(
            found,
            Some(("review", "/skills/review", " the last change"))
        );
        assert_eq!(
            offers.skill("/review"),
            Some(("review", "/skills/review", ""))
        );
        for text in ["/tmp is full", "/off", "review", "/"] {
            assert_eq!(offers.skill(text), None, "{text}");
        }
    }
}
