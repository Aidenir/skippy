use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use skipper_protocol::Timestamp;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{Linear, LinearError, Reference, State, StateKind, Ticket};

/// What every request asks about a ticket.
pub(super) const TICKET_FIELDS: &str = "fragment TicketFields on Issue {
    id identifier title description url updatedAt archivedAt
    state { id name type }
    team { id }
    parent { id }
    assignee { name isMe }
    stateHistory(last: 1) { nodes { startedAt } }
}";

const PAGE: usize = 50;
/// Keeps requests at a reasonable size.
const IDS_PER_REQUEST: usize = 200;
/// More than anyone means to hand to an agent at once.
const MOST_TICKETS: usize = 500;
const MOST_FOUND: usize = 30;

/// How the tickets of a request are chosen, in Linear's own filter format.
struct Selection {
    filter: Value,
    archived: bool,
}

impl Linear {
    /// One ticket with its subtickets and theirs, the ticket itself first.
    pub async fn import(&self, reference: &Reference) -> Result<Vec<Ticket>, LinearError> {
        let Some(ticket) = self.by_reference(reference).await? else {
            return Err(LinearError::Refused(format!(
                "{}-{} does not exist, or you have no access to it",
                reference.team, reference.number
            )));
        };
        let mut tickets = self.below(vec![ticket.id.clone()]).await?;
        tickets.insert(0, ticket);
        Ok(tickets)
    }

    /// Tickets to choose from: the user's open ones, or those that fit some text.
    pub async fn find(&self, text: &str) -> Result<Vec<Ticket>, LinearError> {
        if let Some(reference) = Reference::parse(text)
            && let Some(ticket) = self.by_reference(&reference).await?
        {
            return Ok(vec![ticket]);
        }
        let words: Vec<Value> = text
            .split_whitespace()
            .map(|word| json!({ "title": { "containsIgnoreCaseAndAccent": word } }))
            .collect();
        let filter = if words.is_empty() {
            let closed = ["completed", "canceled", "duplicate"];
            json!({ "assignee": { "isMe": { "eq": true } }, "state": { "type": { "nin": closed } } })
        } else {
            json!({ "and": words })
        };
        let selection = Selection {
            filter,
            archived: false,
        };
        Ok(self.page(&selection, MOST_FOUND, None).await?.nodes)
    }

    /// The tickets that are known, or directly below a known one, and that changed at or
    /// after `since`. Without `since` it is all of them, so that a missing one is gone.
    pub async fn changes(
        &self,
        known: &[String],
        since: Option<Timestamp>,
    ) -> Result<Vec<Ticket>, LinearError> {
        let mut found: Vec<Ticket> = Vec::new();
        for ids in known.chunks(IDS_PER_REQUEST) {
            let mut filter = json!({
                "or": [{ "id": { "in": ids } }, { "parent": { "id": { "in": ids } } }],
            });
            if let Some(since) = since {
                filter["updatedAt"] = json!({ "gte": to_text(since) });
            }
            let selection = Selection {
                filter,
                archived: true,
            };
            found.extend(self.all(&selection, usize::MAX).await?);
        }
        // An old ticket that was moved below a known one can bring its own subtickets.
        let known: BTreeSet<&String> = known.iter().collect();
        let new = found.iter().filter(|ticket| !known.contains(&ticket.id));
        let new: Vec<String> = new.map(|ticket| ticket.id.clone()).collect();
        found.extend(self.below(new).await?);

        // The same ticket can turn up as itself and below its parent.
        let mut seen = BTreeSet::new();
        found.sort_by_key(|ticket| std::cmp::Reverse(ticket.updated_at));
        found.retain(|ticket| seen.insert(ticket.id.clone()));
        Ok(found)
    }

    async fn by_reference(&self, reference: &Reference) -> Result<Option<Ticket>, LinearError> {
        let selection = Selection {
            filter: json!({
                "team": { "key": { "eq": reference.team } },
                "number": { "eq": reference.number },
            }),
            archived: true,
        };
        let mut found = self.page(&selection, 1, None).await?.nodes.into_iter();
        Ok(found.next().filter(|ticket| reference.fits(&ticket.url)))
    }

    /// Everything below these tickets, level by level.
    async fn below(&self, parents: Vec<String>) -> Result<Vec<Ticket>, LinearError> {
        let mut seen: BTreeSet<String> = parents.iter().cloned().collect();
        let mut level = parents;
        let mut tickets: Vec<Ticket> = Vec::new();
        while !level.is_empty() {
            let mut next = Vec::new();
            for ids in level.chunks(IDS_PER_REQUEST) {
                let selection = Selection {
                    filter: json!({ "parent": { "id": { "in": ids } } }),
                    archived: false,
                };
                let room = MOST_TICKETS - tickets.len() - next.len();
                next.extend(self.all(&selection, room).await?);
            }
            next.retain(|ticket| seen.insert(ticket.id.clone()));
            level = next.iter().map(|ticket| ticket.id.clone()).collect();
            tickets.extend(next);
        }
        Ok(tickets)
    }

    async fn all(&self, selection: &Selection, most: usize) -> Result<Vec<Ticket>, LinearError> {
        let mut tickets = Vec::new();
        let mut after = None;
        loop {
            let page = self.page(selection, PAGE, after).await?;
            tickets.extend(page.nodes);
            if tickets.len() > most {
                return Err(LinearError::Refused(format!(
                    "the ticket has more than {MOST_TICKETS} subtickets"
                )));
            }
            if !page.page_info.has_next_page {
                return Ok(tickets);
            }
            after = page.page_info.end_cursor;
        }
    }

    async fn page(
        &self,
        selection: &Selection,
        size: usize,
        after: Option<String>,
    ) -> Result<Page, LinearError> {
        #[derive(Deserialize)]
        struct Data {
            issues: Page,
        }
        let query = format!(
            "query Tickets($filter: IssueFilter, $first: Int, $after: String, $archived: Boolean) {{
                issues(filter: $filter, first: $first, after: $after,
                       includeArchived: $archived, orderBy: updatedAt) {{
                    nodes {{ ...TicketFields }}
                    pageInfo {{ hasNextPage endCursor }}
                }}
            }}
            {TICKET_FIELDS}"
        );
        let variables = json!({
            "filter": selection.filter,
            "first": size,
            "after": after,
            "archived": selection.archived,
        });
        let data: Data = self.ask(&query, variables).await?;
        Ok(data.issues)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(deserialize_with = "tickets")]
    nodes: Vec<Ticket>,
    page_info: PageInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

fn tickets<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Ticket>, D::Error> {
    let issues = Vec::<Issue>::deserialize(from)?;
    Ok(issues.into_iter().map(Ticket::from).collect())
}

/// `TicketFields` as Linear sends it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Issue {
    id: String,
    identifier: String,
    title: String,
    description: Option<String>,
    url: String,
    #[serde(deserialize_with = "from_text")]
    updated_at: Timestamp,
    archived_at: Option<String>,
    state: WorkflowState,
    team: Id,
    parent: Option<Id>,
    assignee: Option<Assignee>,
    state_history: Nodes<Span>,
}

#[derive(Clone, Deserialize)]
pub(super) struct WorkflowState {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: StateKind,
    /// Only asked for when choosing between states.
    #[serde(default)]
    pub position: f64,
}

#[derive(Deserialize)]
pub(super) struct Nodes<T> {
    pub nodes: Vec<T>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assignee {
    name: String,
    is_me: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Span {
    #[serde(deserialize_with = "from_text")]
    started_at: Timestamp,
}

impl From<WorkflowState> for State {
    fn from(state: WorkflowState) -> Self {
        Self {
            id: state.id,
            name: state.name,
            kind: state.kind,
        }
    }
}

impl From<Issue> for Ticket {
    fn from(issue: Issue) -> Self {
        Self {
            id: issue.id,
            identifier: issue.identifier,
            title: issue.title,
            description: issue.description.unwrap_or_default(),
            url: issue.url,
            state: issue.state.into(),
            state_since: issue.state_history.nodes.last().map(|span| span.started_at),
            team_id: issue.team.id,
            parent_id: issue.parent.map(|parent| parent.id),
            mine: issue.assignee.as_ref().is_some_and(|user| user.is_me),
            assignee: issue.assignee.map(|user| user.name),
            archived: issue.archived_at.is_some(),
            updated_at: issue.updated_at,
        }
    }
}

fn from_text<'de, D: Deserializer<'de>>(from: D) -> Result<Timestamp, D::Error> {
    let text = String::deserialize(from)?;
    let time = OffsetDateTime::parse(&text, &Rfc3339).map_err(serde::de::Error::custom)?;
    Ok((time.unix_timestamp_nanos() / 1_000_000)
        .try_into()
        .unwrap_or(0))
}

fn to_text(time: Timestamp) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(time) * 1_000_000)
        .ok()
        .and_then(|time| time.format(&Rfc3339).ok())
        // Reading everything is the safe side of a time that makes no sense.
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}
