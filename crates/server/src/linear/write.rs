use serde::{Deserialize, Serialize};
use serde_json::json;
use skipper_protocol::Timestamp;

use super::read::{Issue, Nodes, TICKET_FIELDS, WorkflowState};
use super::{Linear, LinearError, State, StateKind, Ticket};

/// How far the work on a ticket is. Each team has its own names for this in Linear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Started,
    InReview,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Linear has it now.
    Written,
    /// Linear had this already, or something further along.
    NothingToDo,
    /// It is not assigned to the user, so Skipper left it alone.
    NotYours,
    /// Someone changed the ticket's state after Skipper decided on this one.
    Superseded,
    /// It was deleted, or the user lost access.
    Gone,
    /// Linear said no, and why.
    Refused(String),
}

/// What came of a write, and how the ticket looks after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub outcome: Outcome,
    pub ticket: Option<Ticket>,
}

/// A state Skipper gave a ticket. The time is part of it, because a person can move the
/// ticket away and back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnState {
    pub id: String,
    pub since: Option<Timestamp>,
}

impl OwnState {
    pub fn of(ticket: &Ticket) -> Self {
        Self {
            id: ticket.state.id.clone(),
            since: ticket.state_since,
        }
    }
}

struct Current {
    ticket: Ticket,
    states: Vec<WorkflowState>,
    has_link: bool,
}

impl Linear {
    /// Moves a ticket to a stage, unless someone moved it after `decided_at`.
    /// `set_by_skipper` is the state Skipper last gave it, which does not count as someone.
    pub async fn set_stage(
        &self,
        ticket_id: &str,
        stage: Stage,
        decided_at: Timestamp,
        set_by_skipper: Option<&OwnState>,
    ) -> Result<Written, LinearError> {
        let Some(current) = self.current(ticket_id, "").await? else {
            return Ok(gone());
        };
        let ticket = current.ticket;
        let changed_later = ticket.state_since.is_some_and(|since| since > decided_at)
            && set_by_skipper != Some(&OwnState::of(&ticket));
        let target = next_state(&ticket.state, stage, &current.states);
        let outcome = match target {
            _ if !ticket.mine => Outcome::NotYours,
            None => Outcome::NothingToDo,
            Some(_) if changed_later => Outcome::Superseded,
            Some(state) => return self.set_state(ticket_id, &state.id).await,
        };
        Ok(Written {
            outcome,
            ticket: Some(ticket),
        })
    }

    /// Shows a pull request on a ticket. A link that is there already stays as it is,
    /// because Linear's own GitHub connection fills it with more than Skipper knows.
    pub async fn link_pull_request(
        &self,
        ticket_id: &str,
        url: &str,
        title: &str,
    ) -> Result<Written, LinearError> {
        let Some(current) = self.current(ticket_id, url).await? else {
            return Ok(gone());
        };
        let outcome = if !current.ticket.mine {
            Outcome::NotYours
        } else if current.has_link {
            Outcome::NothingToDo
        } else {
            self.create_link(ticket_id, url, title).await?;
            Outcome::Written
        };
        Ok(Written {
            outcome,
            ticket: Some(current.ticket),
        })
    }

    /// Looks right before writing, because the ticket may have a new owner by now.
    async fn current(&self, ticket_id: &str, link: &str) -> Result<Option<Current>, LinearError> {
        #[derive(Deserialize)]
        struct Data {
            issues: Nodes<Full>,
        }
        #[derive(Deserialize)]
        struct Full {
            #[serde(flatten)]
            issue: Issue,
            workflow: Workflow,
            attachments: Nodes<serde::de::IgnoredAny>,
        }
        #[derive(Deserialize)]
        struct Workflow {
            states: Nodes<WorkflowState>,
        }
        let query = format!(
            "query Current($id: ID!, $link: String!) {{
                issues(filter: {{ id: {{ eq: $id }} }}, first: 1) {{
                    nodes {{
                        ...TicketFields
                        workflow: team {{ states(first: 100) {{ nodes {{ id name type position }} }} }}
                        attachments(filter: {{ url: {{ eq: $link }} }}, first: 1) {{ nodes {{ id }} }}
                    }}
                }}
            }}
            {TICKET_FIELDS}"
        );
        let variables = json!({ "id": ticket_id, "link": link });
        let data: Data = self.ask(&query, variables).await?;
        Ok(data.issues.nodes.into_iter().next().map(|full| Current {
            ticket: full.issue.into(),
            states: full.workflow.states.nodes,
            has_link: !full.attachments.nodes.is_empty(),
        }))
    }

    async fn set_state(&self, ticket_id: &str, state_id: &str) -> Result<Written, LinearError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Data {
            issue_update: Payload,
        }
        #[derive(Deserialize)]
        struct Payload {
            issue: Option<Issue>,
        }
        let query = format!(
            "mutation SetState($id: String!, $state: String!) {{
                issueUpdate(id: $id, input: {{ stateId: $state }}) {{
                    issue {{ ...TicketFields }}
                }}
            }}
            {TICKET_FIELDS}"
        );
        let variables = json!({ "id": ticket_id, "state": state_id });
        let data: Data = self.ask(&query, variables).await?;
        Ok(Written {
            outcome: Outcome::Written,
            ticket: data.issue_update.issue.map(Ticket::from),
        })
    }

    async fn create_link(&self, id: &str, url: &str, title: &str) -> Result<(), LinearError> {
        let query = "mutation Link($input: AttachmentCreateInput!) {
            attachmentCreate(input: $input) { success }
        }";
        let input = json!({ "issueId": id, "url": url, "title": title });
        let _: serde::de::IgnoredAny = self.ask(query, json!({ "input": input })).await?;
        Ok(())
    }
}

fn gone() -> Written {
    Written {
        outcome: Outcome::Gone,
        ticket: None,
    }
}

/// The state to move to. Nothing if the ticket is that far already. A closed ticket stays
/// closed, because opening it again is for people to decide.
fn next_state<'a>(
    current: &State,
    stage: Stage,
    states: &'a [WorkflowState],
) -> Option<&'a WorkflowState> {
    let of_kind = |kind| states.iter().filter(move |state| state.kind == kind);
    let first = |kind| of_kind(kind).min_by(|a, b| a.position.total_cmp(&b.position));
    let started = current.kind == StateKind::Started;
    match stage {
        _ if current.kind.is_closed() => None,
        Stage::Started => first(StateKind::Started).filter(|_| !started),
        Stage::InReview => {
            // Linear has no kind for review, so the name has to tell.
            let review = of_kind(StateKind::Started)
                .find(|state| state.name.to_lowercase().contains("review"));
            let Some(review) = review else {
                return next_state(current, Stage::Started, states);
            };
            let now = states.iter().find(|state| state.id == current.id);
            let is_there = started && now.is_some_and(|now| now.position >= review.position);
            (!is_there).then_some(review)
        }
        Stage::Done => first(StateKind::Completed),
    }
}
