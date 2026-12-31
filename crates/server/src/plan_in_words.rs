//! Planning first for agents that have no way of their own to propose a plan. They are asked to
//! mark it in their answer, and Skipper refuses what could change something until the user has
//! approved it.

use serde::{Deserialize, Serialize};
use skipper_protocol::PlanAnswer;

/// Goes with every message while the agent plans.
pub const RULES: &str = "<system-reminder>\nThe user wants to see a plan before anything \
    changes. Look around as much as you need, but change nothing. Skipper refuses commands and \
    tools that could. If you have to know something from the user first, ask, and end your turn. \
    Once the plan is ready, end your answer with it, between a line that is only \
    <proposed_plan> and a line that is only </proposed_plan>, and do not repeat it elsewhere. \
    The user then approves it or says what to change.\n</system-reminder>";

const OPEN: &str = "<proposed_plan>";
const CLOSE: &str = "</proposed_plan>";

/// What the agent is told in the user's place.
pub fn reply(answer: &PlanAnswer) -> String {
    match (answer.approved, &answer.note) {
        (true, None) => "The user approved the plan. Carry it out now.".to_owned(),
        (true, Some(note)) => {
            format!("The user approved the plan. Carry it out now. They added: {note}")
        }
        (false, Some(note)) => {
            format!("{RULES}\n\nThe user wants to change the plan: {note}")
        }
        (false, None) => {
            format!("{RULES}\n\nThe user did not agree to this plan. Ask what to change.")
        }
    }
}

/// Takes the plan out of an answer while that comes in.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanReader {
    /// The end of what came in, if it could be the beginning of a mark.
    held: String,
    is_inside: bool,
    plan: String,
}

impl PlanReader {
    /// Returns what is not part of the plan.
    pub fn read(&mut self, text: &str) -> String {
        let mut rest = std::mem::take(&mut self.held) + text;
        let mut shown = String::new();
        loop {
            let mark = if self.is_inside { CLOSE } else { OPEN };
            let found = rest.find(mark);
            let end = found.unwrap_or_else(|| {
                let could_begin = |at: &usize| mark.starts_with(&rest[*at..]);
                let mut places = rest.char_indices().map(|(at, _)| at);
                places.find(could_begin).unwrap_or(rest.len())
            });
            if self.is_inside {
                self.plan.push_str(&rest[..end]);
            } else {
                shown.push_str(&rest[..end]);
            }
            if found.is_none() {
                self.held = rest.split_off(end);
                return shown;
            }
            // Only the last plan counts.
            if !self.is_inside {
                self.plan.clear();
            }
            self.is_inside = !self.is_inside;
            rest = rest.split_off(end + mark.len());
        }
    }

    /// The answer is over. Returns what turned out to be no mark.
    pub fn finish(&mut self) -> String {
        let held = std::mem::take(&mut self.held);
        if std::mem::take(&mut self.is_inside) {
            self.plan.push_str(&held);
            return String::new();
        }
        held
    }

    pub fn take_plan(&mut self) -> Option<String> {
        let plan = std::mem::take(&mut self.plan);
        let plan = plan.trim();
        (!plan.is_empty()).then(|| plan.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(parts: &[&str]) -> (String, Option<String>) {
        let mut reader = PlanReader::default();
        let mut shown: String = parts.iter().map(|part| reader.read(part)).collect();
        shown += &reader.finish();
        (shown, reader.take_plan())
    }

    #[test]
    fn the_plan_is_taken_out_of_the_answer() {
        let answer = "Här.\n<proposed_plan>\n1. a < b\n2. </p>\n</proposed_plan>\nOk?";
        let expected = (
            "Här.\n\nOk?".to_owned(),
            Some("1. a < b\n2. </p>".to_owned()),
        );
        assert_eq!(read(&[answer]), expected);
        let letters: Vec<String> = answer.chars().map(String::from).collect();
        let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
        assert_eq!(read(&letters), expected);
    }

    #[test]
    fn other_answers_stay_as_they_are() {
        for answer in [
            "Which one?",
            "a <",
            "<proposed_pla",
            "<b> and </proposed_plan>",
        ] {
            assert_eq!(read(&[answer]), (answer.to_owned(), None));
        }
    }

    #[test]
    fn a_plan_without_an_end_and_a_second_one_count() {
        let (_, plan) = read(&["<proposed_plan>one</propo"]);
        assert_eq!(plan.as_deref(), Some("one</propo"));
        let twice = "<proposed_plan>one</proposed_plan><proposed_plan>two</proposed_plan>";
        assert_eq!(read(&[twice]).1.as_deref(), Some("two"));
    }
}
