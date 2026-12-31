//! A stand-in for GitHub. The real `gh` talks to it through a local socket.
#![allow(dead_code)] // Each test file uses a part of this.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use skipper_protocol::GitHubRepository;
use skipper_server::github::{Address, Gh};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

/// `gh` uses plain HTTP for this name, which it keeps for GitHub's own developers.
pub const HOST: &str = "github.localhost";
const PAGE: usize = 100;
/// Followed by whose it is.
const TOKEN: &str = "not-a-real-token-of-";

pub struct StandIn {
    pub gh: Gh,
    state: Arc<Mutex<State>>,
    folder: TempDir,
}

#[derive(Default)]
pub struct State {
    /// What GitHub says about the main branch.
    pub main_branch: Value,
    pub rules: Value,
    pub bypass: Option<&'static str>,
    pub pulls: BTreeMap<u64, Pull>,
    /// Every request, such as `GET /repos/acme/app/pulls/1`.
    pub requests: Vec<String>,
    /// How many of them counted towards the user's limit.
    pub counted: usize,
    /// Answers with this instead when the request contains the text.
    pub failures: Vec<(&'static str, Failure)>,
    /// Pushed to the first pull request just before it is read in full.
    pub late_push: Option<&'static str>,
    /// What merges were asked for.
    pub merges: Vec<Value>,
    /// The connection is lost right after a merge.
    pub loses_merge_answer: bool,
    /// Merges, and then answers nothing useful any more.
    pub breaks_after_merge: bool,
    /// Whose logins were used.
    pub accounts: BTreeSet<String>,
    /// Hides everything from other accounts.
    pub only_for: Option<&'static str>,
}

#[derive(Clone)]
pub struct Failure {
    pub status: u16,
    pub headers: &'static str,
    pub message: &'static str,
}

/// The values are GitHub's own.
#[derive(Clone)]
pub struct Pull {
    pub state: &'static str,
    /// Whose account merged it, and when.
    pub merged: Option<(&'static str, &'static str)>,
    /// Opened by someone else in the same repository.
    pub by_teammate: bool,
    pub is_draft: bool,
    /// Whether the user opened it, and what they may do in the copy it comes from.
    pub copy: Option<(bool, Option<&'static str>)>,
    pub branch: String,
    pub owner: String,
    pub commit: String,
    pub created_at: &'static str,
    pub updated_at: &'static str,
    pub mergeable: &'static str,
    pub merge_state: &'static str,
    pub review_decision: Option<&'static str>,
    pub requested_reviews: u64,
    pub reviews: Vec<&'static str>,
    pub threads: Vec<Thread>,
    pub checks: Vec<CheckRun>,
    pub statuses: Vec<(&'static str, &'static str)>,
    /// As GitHub lists them.
    pub files: Vec<Value>,
}

#[derive(Clone)]
pub struct Thread {
    /// Nobody when the account is gone. `robot` is an app, and `writer` can push.
    pub author: Option<&'static str>,
    pub text: &'static str,
    pub is_resolved: bool,
}

#[derive(Clone)]
pub struct CheckRun {
    pub name: String,
    pub status: &'static str,
    pub conclusion: Option<&'static str>,
    pub started_at: Option<&'static str>,
    pub completed_at: Option<&'static str>,
    pub app: &'static str,
    pub workflow: &'static str,
    pub suite_status: &'static str,
}

impl CheckRun {
    pub fn done(name: &str, conclusion: &'static str) -> Self {
        Self {
            name: name.into(),
            status: "COMPLETED",
            conclusion: Some(conclusion),
            started_at: Some("2026-12-30T10:00:00Z"),
            completed_at: Some("2026-12-30T10:01:00Z"),
            app: "github-actions",
            workflow: "W_1",
            suite_status: "COMPLETED",
        }
    }

    pub fn running(name: &str) -> Self {
        Self {
            status: "IN_PROGRESS",
            conclusion: None,
            completed_at: None,
            suite_status: "IN_PROGRESS",
            ..Self::done(name, "")
        }
    }
}

impl Default for Pull {
    /// One that is ready to merge.
    fn default() -> Self {
        Self {
            state: "OPEN",
            merged: None,
            by_teammate: false,
            is_draft: false,
            copy: None,
            branch: "topic".into(),
            owner: "acme".into(),
            commit: "commit-1".into(),
            created_at: "2026-12-30T10:00:00Z",
            updated_at: "2026-12-30T10:00:00Z",
            mergeable: "MERGEABLE",
            merge_state: "CLEAN",
            review_decision: None,
            requested_reviews: 0,
            reviews: Vec::new(),
            threads: Vec::new(),
            checks: vec![CheckRun::done("test", "SUCCESS")],
            statuses: Vec::new(),
            files: Vec::new(),
        }
    }
}

pub fn repository() -> GitHubRepository {
    GitHubRepository {
        host: HOST.into(),
        name: "acme/app".into(),
    }
}

pub fn address(number: u32) -> Address {
    Address {
        repository: repository(),
        number,
    }
}

impl StandIn {
    pub fn start() -> Self {
        // Not the usual place on a Mac, whose long path leaves no room for a socket.
        let folder = tempfile::Builder::new()
            .prefix("skipper-gh-")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = folder.path().join("socket");
        let listener = UnixListener::bind(&socket).unwrap();
        let config = format!("version: 1\nhttp_unix_socket: {}\n", socket.display());
        std::fs::write(folder.path().join("config.yml"), config).unwrap();
        sign_in(folder.path(), "someone");

        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(answer(stream, shared.clone()));
            }
        });
        Self {
            gh: gh_with(folder.path()),
            state,
            folder,
        }
    }

    /// Like `gh auth switch`.
    pub fn switch_account(&self, account: &str) {
        sign_in(self.folder.path(), account);
    }

    /// Where `gh` finds its login and the stand-in.
    pub fn config(&self) -> &Path {
        self.folder.path()
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn change(&self, number: u64, change: impl FnOnce(&mut Pull)) {
        change(self.state().pulls.entry(number).or_default());
    }

    /// The requests since the last call, and how many of them counted.
    pub fn take_requests(&self) -> (Vec<String>, usize) {
        let mut state = self.state();
        let counted = std::mem::take(&mut state.counted);
        (std::mem::take(&mut state.requests), counted)
    }
}

/// Signs in to two accounts, with this one active.
fn sign_in(config: &Path, active: &str) {
    let login = format!(
        "{HOST}:
    users:
        someone:
            oauth_token: {TOKEN}someone
        other:
            oauth_token: {TOKEN}other
    user: {active}
    oauth_token: {TOKEN}{active}
"
    );
    // At once, because the server may be reading it.
    let new = config.join("hosts.new");
    std::fs::write(&new, login).unwrap();
    std::fs::rename(new, config.join("hosts.yml")).unwrap();
}

pub fn gh_with(config: &Path) -> Gh {
    let mut environment: Vec<(String, OsString)> =
        vec![("GH_CONFIG_DIR".into(), config.as_os_str().to_owned())];
    // A login from outside must not reach the tests, or the other way around.
    for name in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ] {
        environment.push((name.into(), OsString::new()));
    }
    Gh {
        program: None,
        environment,
        ..Gh::default()
    }
}

async fn answer(stream: UnixStream, state: Arc<Mutex<State>>) -> Option<()> {
    let mut stream = BufReader::new(stream);
    let first = read_line(&mut stream).await?;
    let mut headers = HashMap::new();
    loop {
        let line = read_line(&mut stream).await?;
        let Some((name, value)) = line.split_once(": ") else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.to_owned());
    }
    let mut body = Vec::new();
    if headers.contains_key("transfer-encoding") {
        loop {
            let size = usize::from_str_radix(&read_line(&mut stream).await?, 16).unwrap();
            let mut chunk = vec![0; size + 2];
            stream.read_exact(&mut chunk).await.ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    } else if let Some(length) = headers.get("content-length") {
        body = vec![0; length.parse().unwrap()];
        stream.read_exact(&mut body).await.ok()?;
    }

    let mut words = first.split(' ');
    let (method, target) = (words.next()?, words.next()?);
    // Where a company's own GitHub has everything.
    let target = target.strip_prefix("/api/v3").unwrap_or(target);
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let etag = headers.get("if-none-match").map(String::as_str);
    let (_, account) = headers["authorization"].split_once(TOKEN).unwrap();
    let answer = {
        let mut state = state.lock().unwrap();
        state.answer(account, method, target, &body, etag)?
    };
    stream.write_all(answer.as_bytes()).await.ok()
}

async fn read_line(stream: &mut BufReader<UnixStream>) -> Option<String> {
    let mut line = String::new();
    stream.read_line(&mut line).await.ok()?;
    Some(line.trim_end().to_owned())
}

fn response(status: u16, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Text\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
}

impl State {
    /// Returns nothing to drop the connection.
    fn answer(
        &mut self,
        account: &str,
        method: &str,
        target: &str,
        body: &Value,
        etag: Option<&str>,
    ) -> Option<String> {
        let request = format!("{method} {target}");
        self.requests.push(request.clone());
        self.accounts.insert(account.to_owned());
        if let Some((_, failure)) = self
            .failures
            .iter()
            .find(|(text, _)| request.contains(text))
        {
            self.counted += 1;
            let body = json!({ "message": failure.message }).to_string();
            return Some(response(failure.status, failure.headers, &body));
        }
        let (path, parameters) = target.split_once('?').unwrap_or((target, ""));
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let is_hidden = self.only_for.is_some_and(|only| only != account);
        let found = match (method, &parts[..]) {
            (_, ["repos", ..]) if is_hidden => None,
            ("POST", ["graphql"]) => {
                if let Some(commit) = self.late_push.take() {
                    let pull = self.pulls.get_mut(&1).unwrap();
                    pull.commit = commit.into();
                    pull.checks.clear();
                }
                let query = body["query"].as_str().unwrap();
                Some(if query.contains("defaultBranchRef") {
                    json!({ "data": { "repository": self.main_branch } })
                } else {
                    self.graphql(&body["variables"])
                })
            }
            ("GET", ["user"]) => Some(json!({ "login": account })),
            ("GET", ["repos", "acme", "app", "pulls"]) => Some(self.list(parameters)),
            ("GET", ["repos", "acme", "app", "pulls", number]) => {
                let number = number.parse().unwrap();
                self.pulls.get(&number).map(|pull| pull.rest(number))
            }
            ("GET", ["repos", "acme", "app", "pulls", number, "files"]) => {
                let mut parameters = parameters.split('&');
                let page = parameters.find_map(|it| it.strip_prefix("page="));
                let page = page.unwrap().parse::<usize>().unwrap() - 1;
                let pull = self.pulls.get(&number.parse().unwrap());
                pull.map(|pull| {
                    pull.files
                        .iter()
                        .skip(page * PAGE)
                        .take(PAGE)
                        .cloned()
                        .collect()
                })
            }
            ("PUT", ["repos", "acme", "app", "pulls", number, "merge"]) => {
                return self.merge(number.parse().unwrap(), body);
            }
            ("GET", ["repos", "acme", "app", "commits", commit, list]) => {
                let mut pulls = self.pulls.values();
                let pull = pulls.find(|pull| pull.commit == *commit);
                pull.map(|pull| pull.list(list))
            }
            (
                "GET",
                [
                    "repos",
                    "acme",
                    "app",
                    "collaborators",
                    person,
                    "permission",
                ],
            ) => {
                assert_ne!(*person, "robot");
                let permission = if *person == "writer" { "write" } else { "read" };
                Some(json!({ "permission": permission }))
            }
            (
                "GET",
                [
                    "repos",
                    "acme",
                    "app",
                    "rules",
                    "branches",
                    "release%2Fnext",
                ],
            ) => Some(self.rules.clone()),
            ("GET", ["repos", "acme", "app", "rulesets", "5"]) => {
                Some(json!({ "current_user_can_bypass": self.bypass }))
            }
            _ => panic!("the stand-in does not know {request}"),
        };
        let Some(found) = found else {
            self.counted += 1;
            return Some(response(404, "", r#"{"message":"Not Found"}"#));
        };
        let found = found.to_string();
        let mut hasher = DefaultHasher::new();
        found.hash(&mut hasher);
        let new = format!("\"{:x}\"", hasher.finish());
        let header = format!("Etag: {new}\r\n");
        if etag == Some(&new) {
            return Some(response(304, &header, ""));
        }
        self.counted += 1;
        Some(response(200, &header, &found))
    }

    fn list(&self, parameters: &str) -> Value {
        let head = parameters
            .split('&')
            .find_map(|parameter| parameter.strip_prefix("head="))
            .unwrap()
            .replace("%3A", ":")
            .replace("%2F", "/")
            .replace("%23", "#");
        self.pulls
            .iter()
            .filter(|(_, pull)| format!("{}:{}", pull.owner, pull.branch) == head)
            .map(|(number, pull)| pull.rest(*number))
            .collect()
    }

    fn merge(&mut self, number: u64, request: &Value) -> Option<String> {
        self.merges.push(request.clone());
        let pull = self.pulls.get_mut(&number)?;
        if request["sha"] != pull.commit {
            let body = r#"{"message":"Head branch was modified"}"#;
            return Some(response(409, "", body));
        }
        pull.state = "MERGED";
        pull.merged = Some(("someone", "2026-12-30T12:00:00Z"));
        if self.breaks_after_merge {
            let broken = Failure {
                status: 502,
                headers: "",
                message: "Bad gateway",
            };
            self.failures = vec![("/", broken)];
            return None;
        }
        if self.loses_merge_answer {
            return None;
        }
        Some(response(200, "", r#"{"merged":true}"#))
    }

    fn graphql(&self, variables: &Value) -> Value {
        assert_eq!(variables["owner"], "acme");
        assert_eq!(variables["name"], "app");
        let number = variables["number"].as_u64().unwrap();
        let Some(pull) = self.pulls.get(&number) else {
            return json!({
                "data": { "repository": null },
                "errors": [{ "type": "NOT_FOUND", "message": "Could not resolve" }],
            });
        };
        json!({ "data": { "repository": {
            "viewerDefaultMergeMethod": "SQUASH",
            "mergeCommitAllowed": true,
            "squashMergeAllowed": true,
            "rebaseMergeAllowed": false,
            "pullRequest": pull.graphql(number, variables),
        }}})
    }
}

/// The page after `cursor`, which is the number of entries before it.
fn page(nodes: Vec<Value>, cursor: &Value) -> Value {
    let start = cursor.as_str().map_or(0, |cursor| cursor.parse().unwrap());
    let end = nodes.len().min(start + PAGE);
    json!({
        "pageInfo": {
            "hasNextPage": end < nodes.len(),
            "endCursor": (end > start).then(|| end.to_string()),
        },
        "nodes": nodes[start..end],
    })
}

impl Pull {
    fn rest(&self, number: u64) -> Value {
        json!({
            "number": number,
            "state": if self.state == "OPEN" { "open" } else { "closed" },
            "merged": self.state == "MERGED",
            "draft": self.is_draft,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "head": { "sha": self.commit, "ref": self.branch },
            // Resolving a thread changes nothing here. GitHub does not promise either way.
            "review_comments": self.threads.len(),
            "reviews": self.reviews,
        })
    }

    fn list(&self, name: &str) -> Value {
        if name == "status" {
            return json!({
                "total_count": self.statuses.len(),
                "statuses": self.statuses,
            });
        }
        assert_eq!(name, "check-runs");
        let first_page: Value = self
            .checks
            .iter()
            .take(PAGE)
            .map(|check| json!([check.name, check.status, check.conclusion, check.started_at]))
            .collect();
        json!({ "total_count": self.checks.len(), "check_runs": first_page })
    }

    fn graphql(&self, number: u64, variables: &Value) -> Value {
        let url = format!("https://github.localhost/acme/app/pull/{number}");
        let threads = self.threads.iter().map(|thread| {
            json!({
                "isResolved": thread.is_resolved,
                "path": "src/main.rs",
                "line": 7,
                "comments": { "nodes": [{
                    "author": thread.author.map(|author| json!({
                        "__typename": if author == "robot" { "Bot" } else { "User" },
                        "login": author,
                    })),
                    "body": thread.text,
                    "url": format!("{url}#comment"),
                }]},
            })
        });
        let runs = self.checks.iter().map(|check| {
            json!({
                "__typename": "CheckRun",
                "name": check.name,
                "status": check.status,
                "conclusion": check.conclusion,
                "startedAt": check.started_at,
                "completedAt": check.completed_at,
                "url": format!("{url}/checks"),
                "isRequired": check.name == "test",
                "checkSuite": {
                    "status": check.suite_status,
                    "app": { "slug": check.app },
                    "workflowRun": (check.app == "github-actions")
                        .then(|| json!({ "event": "push", "workflow": { "id": check.workflow } })),
                },
            })
        });
        let statuses = self.statuses.iter().map(|(name, state)| {
            json!({
                "__typename": "StatusContext",
                "context": name,
                "state": state,
                "targetUrl": null,
                "isRequired": false,
            })
        });
        let checks: Vec<Value> = runs.chain(statuses).collect();
        let rollup =
            (!checks.is_empty()).then(|| json!({ "contexts": page(checks, &variables["checks"]) }));
        let reviews: Value = self
            .reviews
            .iter()
            .map(|it| json!({ "state": it }))
            .collect();
        json!({
            "title": "Add a thing",
            "url": url,
            "state": self.state,
            "mergedAt": self.merged.map(|(_, at)| at),
            "mergedBy": self.merged.map(|(by, _)| json!({ "login": by })),
            "isDraft": self.is_draft,
            "author": { "login": "stranger" },
            "isCrossRepository": self.copy.is_some(),
            "viewerDidAuthor": !self.by_teammate && self.copy.is_none_or(|(is_own, _)| is_own),
            "headRepository": match self.copy {
                Some((_, None)) => Value::Null,
                Some((_, permission)) => json!({ "viewerPermission": permission }),
                None => json!({ "viewerPermission": "ADMIN" }),
            },
            "headRefName": self.branch,
            "headRefOid": self.commit,
            "baseRefName": "main",
            "mergeable": self.mergeable,
            "mergeStateStatus": self.merge_state,
            "reviewDecision": self.review_decision,
            "reviewRequests": { "totalCount": self.requested_reviews },
            "latestOpinionatedReviews": { "nodes": reviews },
            "reviewThreads": page(threads.collect(), &variables["threads"]),
            "statusCheckRollup": rollup,
        })
    }
}
