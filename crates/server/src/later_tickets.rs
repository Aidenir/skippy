//! Asks the user before an agent starts on a ticket that was added in Linear later.
//!
//! Anyone in the team can add tickets below the one the user chose, so those are not yet
//! the user's own request. The user can start them in the app at any time.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use skipper_protocol::{
    AskedFirst, ChatId, CommandOutcome, Decision, DecisionId, DecisionKind, DecisionState,
    ProjectTask, QuestionOption, Quote, StartTask, TaskId,
};

use crate::chats::Affected;
use crate::driver::Drivers;
use crate::paths::DataDir;
use crate::store::{Tx, new_id};

const YES: &str = "yes";
const NO: &str = "no";

impl Tx<'_> {
    pub(crate) fn mark_as_later(&self, task: &TaskId) -> Result<()> {
        self.run(
            "INSERT OR IGNORE INTO later_tasks (task_id) VALUES (?1)",
            [&task.0],
        )?;
        Ok(())
    }

    /// Whether the task still needs the user's yes, and what the user was asked about it.
    fn later_task(&self, task: &TaskId) -> Result<Option<Option<DecisionId>>> {
        let decision = self
            .sql
            .prepare_cached("SELECT decision_id FROM later_tasks WHERE task_id = ?1")?
            .query_row([&task.0], |row| row.get::<_, Option<String>>(0))
            .optional()?;
        Ok(decision.map(|id| id.map(DecisionId)))
    }

    /// Why an agent cannot start this task now, if the user has to say yes first. Asks the
    /// user if that has not happened yet.
    pub(crate) fn must_wait_for_yes(
        &self,
        task: &ProjectTask,
        chat: &ChatId,
    ) -> Result<Option<String>> {
        let Some(asked) = self.later_task(&task.id)? else {
            return Ok(None);
        };
        // Nobody can start it anyway, and starting it says why.
        if task.closed.is_some() || !self.task_chats(&task.id)?.is_empty() {
            return Ok(None);
        }
        let decision = match asked {
            Some(id) => self.decision(&id)?,
            None => None,
        };
        let state = decision.map(|decision| decision.state);
        if let Some(DecisionState::Answered(_)) = state {
            return Ok(Some(
                "The user does not want an agent to start on this ticket.".into(),
            ));
        }
        if self.is_allowed(AskedFirst::RelatedTickets, chat)? {
            return Ok(None);
        }
        if state != Some(DecisionState::Open) {
            self.ask_about_later_task(task)?;
        }
        Ok(Some(
            "This ticket was added after the user chose the project's ticket, so Skipper has \
             asked the user about it. An agent starts on it by itself if the user says yes. \
             Go on with the rest until then."
                .into(),
        ))
    }

    fn ask_about_later_task(&self, task: &ProjectTask) -> Result<()> {
        let ticket = match &task.ticket_id {
            Some(id) => self.ticket(id)?,
            None => None,
        };
        let name = ticket
            .as_ref()
            .map_or("a ticket", |ticket| ticket.key.as_str());
        let option = |id: &str, label: &str| QuestionOption {
            id: id.into(),
            label: label.into(),
            description: None,
        };
        let decision = Decision {
            id: DecisionId(new_id()),
            kind: DecisionKind::RelatedTicket,
            text: format!("Start on {name}, which was added later?"),
            details: Some(
                "It was added in Linear after you chose this project's ticket, and an agent \
                 wants to start on it."
                    .into(),
            ),
            quote: ticket.as_ref().map(|ticket| Quote {
                author: "Linear".into(),
                text: ticket.title.clone(),
                url: Some(ticket.url.clone()),
            }),
            quotes: Vec::new(),
            options: vec![option(YES, "Start"), option(NO, "Leave it")],
            project_id: Some(task.project_id.clone()),
            task_id: Some(task.id.clone()),
            pull_request_id: None,
            created_at: self.now,
            state: DecisionState::Open,
        };
        self.put_decision(&decision)?;
        self.run(
            "UPDATE later_tasks SET decision_id = ?2 WHERE task_id = ?1",
            params![task.id.0, decision.id.0],
        )?;
        Ok(())
    }

    /// Someone who may do so has started the task, or closed it. Nothing is left to ask.
    pub(crate) fn settle_later_task(&self, task: &TaskId) -> Result<()> {
        if let Some(Some(decision)) = self.later_task(task)? {
            self.withdraw_decision(&decision)?;
        }
        Ok(())
    }

    /// Starts the task if the user said yes. Returns nothing if the decision is about
    /// something else. If the task cannot be started, the decision has to stay open.
    pub(crate) fn answer_about_later_task(
        &self,
        decision: &Decision,
        option: &str,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<Option<(CommandOutcome, Affected)>> {
        let Some(task) = &decision.task_id else {
            return Ok(None);
        };
        if self.later_task(task)?.flatten().as_ref() != Some(&decision.id) {
            return Ok(None);
        }
        if option != YES {
            return Ok(Some((CommandOutcome::Done, Vec::new())));
        }
        let command = StartTask {
            task_id: task.clone(),
            agent_id: None,
        };
        let (outcome, affected) = self.begin_task(&command, drivers, dir)?;
        let outcome = match outcome {
            CommandOutcome::Failed(failure) => CommandOutcome::Failed(failure),
            _ => CommandOutcome::Done,
        };
        Ok(Some((outcome, affected)))
    }
}
