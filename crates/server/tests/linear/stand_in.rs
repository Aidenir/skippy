//! Acts like Linear, over HTTP on this machine. It refuses requests that Linear's own
//! schema does not allow, and answers only what was asked for.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use apollo_compiler::ast::Value as Literal;
use apollo_compiler::executable::{Field, Selection, SelectionSet};
use apollo_compiler::request::coerce_variable_values;
use apollo_compiler::validation::Valid;
use apollo_compiler::{ExecutableDocument, Schema};
use serde_json::{Map, Value, json};
use skipper_protocol::Timestamp;
use skipper_server::linear::Key;
use skipper_server::store::now;
use time::OffsetDateTime;
use time::macros::format_description;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub const KEY: &str = "stand-in-key";

/// What goes wrong with one request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trouble {
    /// Hangs up without looking at the request.
    HangUp,
    /// HTTP status, error code and `Retry-After`.
    Answer(u16, &'static str, Option<u64>),
    /// Answers as usual, but after a while.
    Slow,
    /// Wants no requests for an hour, and says so after a while.
    SlowLimit,
    /// Something between Skipper and Linear answers instead.
    OtherPage,
}

#[derive(Default)]
pub struct World {
    pub issues: Vec<Value>,
    pub troubles: VecDeque<Trouble>,
    /// The names of the requests that arrived.
    pub requests: Vec<String>,
    pub key_removed: bool,
    /// Does the next request with this name, and then the answer is lost.
    pub lose_answer_to: Option<&'static str>,
}

#[derive(Clone)]
pub struct StandIn {
    world: Arc<Mutex<World>>,
    schema: Arc<Valid<Schema>>,
    pub url: String,
}

pub fn text(time: Timestamp) -> String {
    let format =
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(time) * 1_000_000)
        .unwrap()
        .format(format)
        .unwrap()
}

fn states() -> Value {
    // Not in order, as Linear does not promise one.
    json!([
        { "id": "done", "name": "Done", "type": "completed", "position": 4.0 },
        { "id": "merged", "name": "Ready to ship", "type": "started", "position": 3.5 },
        { "id": "review", "name": "In Review", "type": "started", "position": 3.0 },
        { "id": "progress", "name": "In Progress", "type": "started", "position": 2.0 },
        { "id": "released", "name": "Released", "type": "completed", "position": 5.0 },
        { "id": "todo", "name": "Todo", "type": "unstarted", "position": 1.0 },
        { "id": "canceled", "name": "Canceled", "type": "canceled", "position": 6.0 },
        { "id": "odd", "name": "Odd", "type": "added next year", "position": 7.0 },
    ])
}

impl StandIn {
    pub async fn start() -> Self {
        let schema = Schema::parse_and_validate(include_str!("schema.graphql"), "schema.graphql");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stand_in = Self {
            world: Arc::default(),
            schema: Arc::new(schema.unwrap()),
            url: format!("http://{}/graphql", listener.local_addr().unwrap()),
        };
        let server = stand_in.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = server.clone();
                tokio::spawn(async move { server.serve(stream).await });
            }
        });
        stand_in
    }

    pub fn key() -> Key {
        Key::new(KEY).unwrap()
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    /// Adds a ticket that belongs to the user and was last changed long ago.
    pub fn add(&self, id: &str, parent: Option<&str>) {
        let mut world = self.world();
        let number = world.issues.len() + 1;
        let old = text(1_700_000_000_000 + number as u64);
        world.issues.push(json!({
            "id": id,
            "identifier": format!("ABC-{number}"),
            "number": number,
            "title": format!("Title of {id}"),
            "description": null,
            "url": format!("https://linear.app/acme/issue/ABC-{number}/title"),
            "updatedAt": old,
            "archivedAt": null,
            "state": { "id": "todo", "name": "Todo", "type": "unstarted", "position": 1.0 },
            "team": { "id": "team", "key": "ABC", "states": states() },
            "parent": parent.map(|id| json!({ "id": id })),
            "assignee": { "name": "Kim", "isMe": true },
            "stateHistory": [{ "startedAt": old }],
            "attachments": [],
        }));
    }

    /// Changes a ticket the way a person would in Linear.
    pub fn change(&self, id: &str, at: Timestamp, change: impl FnOnce(&mut Value)) {
        let mut world = self.world();
        let issue = world.issue(id).unwrap();
        change(issue);
        issue["updatedAt"] = text(at).into();
    }

    pub fn move_to(&self, id: &str, state: &str, at: Timestamp) {
        self.change(id, at, |issue| set_state(issue, state, at));
    }

    pub fn delete(&self, id: &str) {
        self.world().issues.retain(|issue| issue["id"] != id);
    }

    pub fn give_away(&self, id: &str) {
        self.change(id, now(), |issue| {
            issue["assignee"] = json!({ "name": "Robin", "isMe": false });
        });
    }

    pub fn state(&self, id: &str) -> String {
        let mut world = self.world();
        world.issue(id).unwrap()["state"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub fn links(&self, id: &str) -> Vec<Value> {
        let mut world = self.world();
        world.issue(id).unwrap()["attachments"]
            .as_array()
            .unwrap()
            .clone()
    }

    pub fn trouble(&self, troubles: &[Trouble]) {
        self.world().troubles.extend(troubles);
    }

    pub fn count(&self, request: &str) -> usize {
        let world = self.world();
        world
            .requests
            .iter()
            .filter(|name| *name == request)
            .count()
    }

    async fn serve(&self, stream: TcpStream) {
        let mut stream = BufReader::new(stream);
        while let Some((key, body)) = read_request(&mut stream).await {
            let trouble = self.world().troubles.pop_front();
            if matches!(trouble, Some(Trouble::Slow | Trouble::SlowLimit)) {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            let (status, wait, answer) = match trouble {
                Some(Trouble::HangUp) => return,
                Some(Trouble::Answer(status, code, wait)) => (status, wait, refusal(code, code)),
                Some(Trouble::SlowLimit) => (429, Some(3600), refusal("RATELIMITED", "Wait")),
                Some(Trouble::OtherPage) => (200, None, "<html>Sign in</html>".into()),
                Some(Trouble::Slow) | None => {
                    let (status, answer) = self.answer(&key, &body);
                    if self.loses_answer() {
                        return;
                    }
                    (status, None, answer)
                }
            };
            let wait = wait.map_or(String::new(), |wait| format!("Retry-After: {wait}\r\n"));
            let length = answer.len();
            let response = format!(
                "HTTP/1.1 {status} Status\r\n{wait}Content-Length: {length}\r\n\r\n{answer}"
            );
            if stream.write_all(response.as_bytes()).await.is_err() {
                return;
            }
        }
    }

    fn loses_answer(&self) -> bool {
        let mut world = self.world();
        let last = world.requests.last().map(String::as_str);
        let loses = last.is_some() && last == world.lose_answer_to;
        if loses {
            world.lose_answer_to = None;
        }
        loses
    }

    fn answer(&self, key: &str, body: &[u8]) -> (u16, String) {
        let request: Value = serde_json::from_slice(body).unwrap();
        let query = request["query"].as_str().unwrap();
        let document = ExecutableDocument::parse_and_validate(&self.schema, query, "request")
            .unwrap_or_else(|error| panic!("Linear would refuse this request: {error}"));
        let operation = document.operations.get(None).unwrap();
        let variables = serde_json::from_value(request["variables"].clone()).unwrap();
        let variables = coerce_variable_values(&self.schema, operation, &variables)
            .unwrap_or_else(|error| panic!("Linear would refuse these variables: {error:?}"));
        let variables = serde_json::to_value(&*variables).unwrap();

        let mut world = self.world();
        world
            .requests
            .push(operation.name.as_ref().unwrap().to_string());
        if key != KEY || world.key_removed {
            let refusal = refusal("AUTHENTICATION_ERROR", "Authentication required");
            return (401, refusal);
        }
        let asked = Asked {
            document: &document,
            variables: &variables,
        };
        let mut data = Map::new();
        for field in asked.fields(&operation.selection_set) {
            let arguments = asked.arguments(field);
            let result = match field.name.as_str() {
                "viewer" => json!({ "name": "Kim", "organization": { "name": "Acme" } }),
                "issues" => world.issues(&arguments),
                "issueUpdate" => {
                    let issue = world.issue(arguments["id"].as_str().unwrap());
                    let Some(issue) = issue else {
                        return (200, refusal("INPUT_ERROR", "Entity not found: Issue"));
                    };
                    let time = now();
                    set_state(issue, arguments["input"]["stateId"].as_str().unwrap(), time);
                    issue["updatedAt"] = text(time).into();
                    json!({ "success": true, "issue": issue })
                }
                "attachmentCreate" => {
                    world.attach(&arguments["input"]);
                    json!({ "success": true })
                }
                other => panic!("the stand-in does not know {other}"),
            };
            data.insert(
                field.response_key().to_string(),
                asked.select(&result, &field.selection_set),
            );
        }
        (200, json!({ "data": data }).to_string())
    }
}

impl World {
    pub fn issue(&mut self, id: &str) -> Option<&mut Value> {
        self.issues.iter_mut().find(|issue| issue["id"] == id)
    }

    fn issues(&self, arguments: &Value) -> Value {
        let mut found: Vec<&Value> = self
            .issues
            .iter()
            .filter(|issue| arguments["includeArchived"] == true || issue["archivedAt"].is_null())
            .filter(|issue| matches(issue, &arguments["filter"]))
            .collect();
        found.sort_by_key(|issue| std::cmp::Reverse(issue["updatedAt"].as_str()));
        let start = arguments["after"].as_str().map_or(0, |after| {
            1 + found.iter().position(|issue| issue["id"] == after).unwrap()
        });
        let size = arguments["first"].as_u64().unwrap_or(50) as usize;
        let page: Vec<&Value> = found.iter().skip(start).take(size).copied().collect();
        json!({
            "pageInfo": {
                "hasNextPage": found.len() > start + size,
                "endCursor": page.last().map(|issue| &issue["id"]),
            },
            "nodes": page,
        })
    }

    /// The same link on the same ticket is one link, as Linear promises.
    fn attach(&mut self, input: &Value) {
        let issue = self.issue(input["issueId"].as_str().unwrap()).unwrap();
        issue["updatedAt"] = text(now()).into();
        let links = issue["attachments"].as_array_mut().unwrap();
        links.retain(|link| link["url"] != input["url"]);
        links.push(json!({ "id": "link", "url": input["url"], "title": input["title"] }));
    }
}

fn set_state(issue: &mut Value, id: &str, at: Timestamp) {
    let states = states();
    let mut states = states.as_array().unwrap().iter();
    issue["state"] = states.find(|state| state["id"] == id).unwrap().clone();
    let history = issue["stateHistory"].as_array_mut().unwrap();
    history.push(json!({ "startedAt": text(at) }));
}

fn refusal(code: &str, message: &str) -> String {
    let error = json!({ "message": message, "extensions": { "code": code } });
    json!({ "errors": [error] }).to_string()
}

/// Linear's filters, as far as Skipper uses them.
fn matches(value: &Value, filter: &Value) -> bool {
    let Some(filter) = filter.as_object() else {
        return true;
    };
    let list = |list: &Value| list.as_array().unwrap().clone();
    filter.iter().all(|(name, wanted)| match name.as_str() {
        "and" => list(wanted).iter().all(|filter| matches(value, filter)),
        "or" => list(wanted).iter().any(|filter| matches(value, filter)),
        "eq" => value == wanted || (value.is_number() && value.as_f64() == wanted.as_f64()),
        "in" => list(wanted).contains(value),
        "nin" => !list(wanted).contains(value),
        // The times in this file all have the same length.
        "gte" => time_of(value) >= time_of(wanted),
        "containsIgnoreCaseAndAccent" => {
            let lower = |value: &Value| value.as_str().unwrap().to_lowercase();
            lower(value).contains(&lower(wanted))
        }
        field => matches(&value[field], wanted),
    })
}

fn time_of(value: &Value) -> OffsetDateTime {
    let format = time::format_description::well_known::Rfc3339;
    OffsetDateTime::parse(value.as_str().unwrap(), &format).unwrap()
}

struct Asked<'a> {
    document: &'a ExecutableDocument,
    variables: &'a Value,
}

impl<'a> Asked<'a> {
    fn fields(&self, set: &'a SelectionSet) -> Vec<&'a Field> {
        let fields = set.selections.iter().flat_map(|selection| match selection {
            Selection::Field(field) => vec![&**field],
            Selection::FragmentSpread(spread) => {
                self.fields(&self.document.fragments[&spread.fragment_name].selection_set)
            }
            Selection::InlineFragment(inline) => self.fields(&inline.selection_set),
        });
        fields.collect()
    }

    /// Only the fields that were asked for.
    fn select(&self, value: &Value, set: &'a SelectionSet) -> Value {
        if set.selections.is_empty() || value.is_null() {
            return value.clone();
        }
        if let Some(values) = value.as_array() {
            return values.iter().map(|value| self.select(value, set)).collect();
        }
        let fields = self.fields(set).into_iter().map(|field| {
            let mut found = value[field.name.as_str()].clone();
            let is_connection = field.ty().inner_named_type().ends_with("Connection");
            if let Some(all) = found.as_array_mut().filter(|_| is_connection) {
                let arguments = self.arguments(field);
                all.retain(|value| matches(value, &arguments["filter"]));
                if let Some(last) = arguments["last"].as_u64() {
                    all.drain(..all.len().saturating_sub(last as usize));
                }
                found = json!({ "nodes": all });
            }
            let key = field.response_key().to_string();
            (key, self.select(&found, &field.selection_set))
        });
        Value::Object(fields.collect())
    }

    fn arguments(&self, field: &Field) -> Value {
        let arguments = field.arguments.iter();
        let arguments = arguments.map(|argument| {
            let value = self.literal(&argument.value);
            (argument.name.to_string(), value)
        });
        Value::Object(arguments.collect())
    }

    fn literal(&self, value: &Literal) -> Value {
        match value {
            Literal::Null => Value::Null,
            Literal::Enum(name) => name.as_str().into(),
            Literal::Variable(name) => self.variables[name.as_str()].clone(),
            Literal::String(text) => text.as_str().into(),
            Literal::Float(number) => number.try_to_f64().unwrap().into(),
            Literal::Int(number) => number.try_to_i32().unwrap().into(),
            Literal::Boolean(value) => (*value).into(),
            Literal::List(values) => values.iter().map(|value| self.literal(value)).collect(),
            Literal::Object(fields) => {
                let fields = fields.iter();
                let fields = fields.map(|(name, value)| (name.to_string(), self.literal(value)));
                Value::Object(fields.collect())
            }
        }
    }
}

/// The key and the body.
async fn read_request(stream: &mut BufReader<TcpStream>) -> Option<(String, Vec<u8>)> {
    let mut key = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let Some((name, value)) = line.split_once(": ") else {
            if line == "\r\n" {
                break;
            }
            continue;
        };
        match name.to_ascii_lowercase().as_str() {
            "authorization" => key = value.trim().to_owned(),
            "content-length" => length = value.trim().parse().unwrap(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    Some((key, body))
}
