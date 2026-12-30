//! Talks to GitHub through the user's own `gh`. Skipper never stores a token. With more
//! than one account it only hands `gh` the token that `gh` itself keeps.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;
use skipper_protocol::Timestamp;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::programs::find_program;
use crate::store::now;

/// Tokens that `gh` takes from its environment.
const TOKENS: [&str; 4] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

const TIMEOUT: Duration = Duration::from_secs(30);
/// GitHub asks for at least this when it does not say how long to wait.
const LIMIT_WAIT_MS: u64 = 60 * 1000;

#[derive(Debug, Clone, Default)]
pub struct Gh {
    /// Where `gh` is, if it should not be searched for.
    pub program: Option<PathBuf>,
    /// Added to the server's own environment.
    pub environment: Vec<(String, OsString)>,
    /// The account to use, instead of the one that is active in `gh`.
    pub login: Option<Login>,
    /// Hosts that turned out to be the user's own. See `knows`.
    pub known: Arc<Mutex<HashSet<String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub host: String,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// `gh` is not installed.
    Missing,
    NotSignedIn,
    /// GitHub no longer accepts the login that `gh` has.
    SignInRejected,
    /// GitHub wants no more requests until then.
    Limited {
        until: Timestamp,
    },
    Unreachable(String),
    /// It does not exist, or this user may not see it. GitHub does not say which.
    NotFound,
    /// Anything else, in GitHub's words.
    Refused(String),
}

impl Problem {
    /// Whether every other request would end the same way.
    pub fn is_general(&self) -> bool {
        match self {
            Self::Missing | Self::Limited { .. } | Self::Unreachable(_) => true,
            // A company's own GitHub has a login of its own.
            Self::NotSignedIn | Self::SignInRejected | Self::NotFound | Self::Refused(_) => false,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "GitHub's program gh is not installed on the server"),
            Self::NotSignedIn => write!(f, "gh is not signed in on the server"),
            Self::SignInRejected => {
                write!(f, "GitHub does not accept the login of gh on the server")
            }
            Self::Limited { .. } => write!(f, "GitHub's limit for requests is reached"),
            Self::Unreachable(detail) => write!(f, "GitHub cannot be reached: {detail}"),
            Self::NotFound => write!(
                f,
                "GitHub does not show it to the account of gh on the server"
            ),
            Self::Refused(message) => write!(f, "GitHub refused: {message}"),
        }
    }
}

impl std::error::Error for Problem {}

pub(super) struct Reply {
    pub etag: Option<String>,
    pub body: Value,
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Gh {
    /// Returns nothing when it is still the same as when GitHub gave this `etag`. That
    /// answer does not count towards the user's limit.
    pub(super) async fn get(
        &self,
        host: &str,
        path: &str,
        parameters: &[(&str, &str)],
        etag: Option<&str>,
    ) -> Result<Option<Reply>, Problem> {
        let mut arguments = vec!["--method=GET".to_owned(), path.to_owned()];
        for (name, value) in parameters {
            arguments.push(format!("--raw-field={name}={value}"));
        }
        if let Some(etag) = etag {
            arguments.push(format!("--header=If-None-Match: {etag}"));
        }
        let response = self.call(host, &arguments, None).await?;
        if response.status == 304 {
            return Ok(None);
        }
        response.reply().map(Some)
    }

    /// Whose login is used.
    pub async fn account(&self, host: &str) -> Result<String, Problem> {
        let reply = self.get(host, "/user", &[], None).await?;
        let login = reply.and_then(|reply| Some(reply.body["login"].as_str()?.to_owned()));
        login.ok_or_else(|| Problem::Refused("it did not say whose login this is".into()))
    }

    pub(super) async fn put(&self, host: &str, path: &str, body: &Value) -> Result<Reply, Problem> {
        let arguments = [
            "--method=PUT".to_owned(),
            path.to_owned(),
            "--input=-".to_owned(),
        ];
        self.call(host, &arguments, Some(body)).await?.reply()
    }

    pub(super) async fn graphql(
        &self,
        host: &str,
        query: &str,
        variables: Value,
    ) -> Result<Value, Problem> {
        let body = serde_json::json!({ "query": query, "variables": variables });
        let arguments = ["graphql".to_owned(), "--input=-".to_owned()];
        let response = self.call(host, &arguments, Some(&body)).await?;
        let limited = response.limit();
        let mut reply = response.reply()?;
        // Errors here come with a status that says all is well.
        if let Some(error) = reply.body["errors"].get(0) {
            return Err(match error["type"].as_str() {
                Some("RATE_LIMITED" | "RATE_LIMIT") => limited,
                Some("NOT_FOUND") => Problem::NotFound,
                _ => Problem::Refused(error["message"].as_str().unwrap_or_default().to_owned()),
            });
        }
        Ok(reply.body["data"].take())
    }

    async fn call(
        &self,
        host: &str,
        arguments: &[String],
        body: Option<&Value>,
    ) -> Result<Response, Problem> {
        if !self.knows(host).await? {
            return Err(Problem::NotSignedIn);
        }
        let mut command = self.command();
        command.args(["api", "--include", "--hostname", host]);
        command.args(arguments);
        let login = self.login.as_ref().filter(|login| login.host == host);
        if let Some(login) = login
            && !self.has_outside_token(host)
        {
            let token = self.token(login).await?;
            // `gh` looks at the second one for a company's own GitHub.
            command.env("GH_TOKEN", &token);
            command.env("GH_ENTERPRISE_TOKEN", &token);
        }
        let output = run(command, body).await?;
        Response::parse(&output.stdout).ok_or_else(|| {
            if output.status.code() == Some(4) {
                Problem::NotSignedIn
            } else {
                Problem::Unreachable(String::from_utf8_lossy(&output.stderr).trim().to_owned())
            }
        })
    }

    /// Whether the user has a login for this GitHub. Agents can name any address, and `gh`
    /// would contact it, with a token from the environment if there is one.
    async fn knows(&self, host: &str) -> Result<bool, Problem> {
        if host == "github.com" || self.variable("GH_HOST").is_some_and(|own| own == host) {
            return Ok(true);
        }
        let known = || self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known().contains(host) {
            return Ok(true);
        }
        // This only looks at what `gh` has stored.
        let mut command = self.command();
        command.args(["auth", "token", "--hostname", host]);
        for name in TOKENS {
            command.env_remove(name);
        }
        let output = run(command, None).await?;
        let is_known = output.status.success() && !output.stdout.trim_ascii().is_empty();
        if is_known {
            known().insert(host.to_owned());
        }
        Ok(is_known)
    }

    /// Fails when `gh` is not signed in to that account. It never takes another one.
    async fn token(&self, login: &Login) -> Result<String, Problem> {
        let mut command = self.command();
        command.args(["auth", "token", "--hostname", &login.host]);
        command.args(["--user", &login.account]);
        let output = run(command, None).await?;
        let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if output.status.success() && !token.is_empty() {
            Ok(token)
        } else {
            Err(Problem::NotSignedIn)
        }
    }

    /// Whether the server was started with a token that `gh` uses for this GitHub. It
    /// belongs to one account already.
    pub(super) fn has_outside_token(&self, host: &str) -> bool {
        let names = if is_company_server(host) {
            ["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"]
        } else {
            ["GH_TOKEN", "GITHUB_TOKEN"]
        };
        names.iter().any(|name| self.variable(name).is_some())
    }

    /// What `gh` finds in its environment.
    fn variable(&self, name: &str) -> Option<OsString> {
        let own = self.environment.iter().find(|(own, _)| own == name);
        let value = own.map(|(_, value)| value.clone());
        let value = value.or_else(|| std::env::var_os(name));
        value.filter(|value| !value.is_empty())
    }

    fn command(&self) -> Command {
        let mut command = Command::new(find_program("gh", self.program.as_deref()));
        command
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            // These would add colours or more text to the output.
            .env_remove("GH_FORCE_TTY")
            .env_remove("CLICOLOR_FORCE")
            .env_remove("GH_DEBUG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }
}

/// `gh` keeps separate tokens for GitHub itself and for servers that companies run.
fn is_company_server(host: &str) -> bool {
    !matches!(host, "github.com" | "github.localhost") && !host.ends_with(".ghe.com")
}

async fn run(mut command: Command, body: Option<&Value>) -> Result<Output, Problem> {
    let mut child = command.spawn().map_err(|error| match error.kind() {
        ErrorKind::NotFound => Problem::Missing,
        _ => Problem::Unreachable(format!("gh did not start: {error}")),
    })?;
    let input = child.stdin.take();
    let finished = async {
        if let (Some(mut input), Some(body)) = (input, body) {
            // If gh is gone already, its output says why.
            let _ = input.write_all(body.to_string().as_bytes()).await;
        }
        child.wait_with_output().await
    };
    tokio::time::timeout(TIMEOUT, finished)
        .await
        .map_err(|_| Problem::Unreachable("it did not answer in time".into()))?
        .map_err(|error| Problem::Unreachable(error.to_string()))
}

impl Response {
    /// Returns nothing if `gh` stopped before it got an answer.
    fn parse(output: &[u8]) -> Option<Self> {
        let mut lines = output.split_inclusive(|byte| *byte == b'\n');
        let mut length = 0;
        let mut next = || {
            let line = lines.next()?;
            length += line.len();
            Some(String::from_utf8_lossy(line).trim().to_owned())
        };
        let first = next()?;
        let mut words = first.split(' ');
        if !words.next()?.starts_with("HTTP/") {
            return None;
        }
        let status = words.next()?.parse().ok()?;
        let mut headers = Vec::new();
        while let Some(line) = next().filter(|line| !line.is_empty()) {
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
        Some(Self {
            status,
            headers,
            body: output[length..].to_vec(),
        })
    }

    fn header(&self, name: &str) -> Option<&str> {
        let (_, value) = self.headers.iter().find(|(header, _)| header == name)?;
        Some(value)
    }

    fn reply(self) -> Result<Reply, Problem> {
        let body: Option<Value> = serde_json::from_slice(&self.body).ok();
        if let (200..=299, Some(body)) = (self.status, &body) {
            return Ok(Reply {
                etag: self.header("etag").map(str::to_owned),
                body: body.clone(),
            });
        }
        let message = body
            .as_ref()
            .and_then(|body| body["message"].as_str())
            .unwrap_or("it gave an answer that Skipper cannot read");
        let is_limit = self.header("retry-after").is_some()
            || self.header("x-ratelimit-remaining") == Some("0")
            || message.to_ascii_lowercase().contains("rate limit");
        Err(match self.status {
            401 => Problem::SignInRejected,
            429 => self.limit(),
            403 if is_limit => self.limit(),
            404 => Problem::NotFound,
            500.. => Problem::Unreachable(format!("it answered with error {}", self.status)),
            _ => Problem::Refused(message.to_owned()),
        })
    }

    fn limit(&self) -> Problem {
        let number = |name| self.header(name)?.parse::<u64>().ok();
        let now = now();
        let until = match (number("retry-after"), number("x-ratelimit-reset")) {
            (Some(seconds), _) => now + seconds * 1000,
            (None, Some(reset)) if self.header("x-ratelimit-remaining") == Some("0") => {
                reset * 1000
            }
            _ => 0,
        };
        // The clocks may differ, so a time in the past is no reason to rush.
        Problem::Limited {
            until: until.max(now + LIMIT_WAIT_MS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_for_another_github_does_not_decide_the_account() {
        for (given, here, at_a_company) in [
            ("GH_TOKEN", true, false),
            ("GITHUB_TOKEN", true, false),
            ("GH_ENTERPRISE_TOKEN", false, true),
            ("GITHUB_ENTERPRISE_TOKEN", false, true),
        ] {
            let value = |name| if name == given { "example" } else { "" };
            let gh = Gh {
                environment: TOKENS
                    .map(|name| (name.to_owned(), value(name).into()))
                    .into(),
                ..Gh::default()
            };
            assert_eq!(gh.has_outside_token("github.com"), here, "{given}");
            assert_eq!(gh.has_outside_token("example.ghe.com"), here, "{given}");
            let company = gh.has_outside_token("github.example.com");
            assert_eq!(company, at_a_company, "{given}");
        }
    }
}
