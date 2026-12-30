use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Account, Key, LinearError};
use crate::store::now;

pub const ENDPOINT: &str = "https://api.linear.app/graphql";

const TIMEOUT: Duration = Duration::from_secs(30);
/// For when Linear says to wait but not for how long.
const USUAL_WAIT: Duration = Duration::from_secs(5 * 60);
/// Its limits are per hour.
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

/// A connection to one Linear workspace, as the user the key belongs to.
#[derive(Clone)]
pub struct Linear {
    http: Client,
    endpoint: String,
    /// Until when Linear wants no more requests, for this one and its clones.
    quiet_until: Arc<Mutex<Option<Instant>>>,
}

#[derive(Deserialize)]
struct Answer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
    #[serde(default)]
    extensions: Extensions,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Extensions {
    code: Option<String>,
    user_presentable_message: Option<String>,
}

impl Linear {
    /// `endpoint` is `ENDPOINT`, except in tests.
    pub fn new(key: &Key, endpoint: &str) -> Result<Self, LinearError> {
        let mut key = HeaderValue::from_str(key.secret()).map_err(|_| LinearError::BadKey)?;
        // Keeps it out of debug output.
        key.set_sensitive(true);
        let http = Client::builder()
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, key)]))
            .user_agent(concat!("Skipper/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            // The key goes to Linear and nowhere else.
            .redirect(Policy::none())
            .build()
            .map_err(unreachable)?;
        Ok(Self {
            http,
            endpoint: endpoint.to_owned(),
            quiet_until: Arc::default(),
        })
    }

    /// Who the key belongs to.
    pub async fn account(&self) -> Result<Account, LinearError> {
        #[derive(Deserialize)]
        struct Data {
            viewer: Viewer,
        }
        #[derive(Deserialize)]
        struct Viewer {
            name: String,
            organization: Organization,
        }
        #[derive(Deserialize)]
        struct Organization {
            name: String,
        }
        let query = "query Account { viewer { name organization { name } } }";
        let data: Data = self.ask(query, json!({})).await?;
        Ok(Account {
            workspace: data.viewer.organization.name,
            user: data.viewer.name,
            connected_at: now(),
        })
    }

    pub(super) async fn ask<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, LinearError> {
        let quiet_until = *self.quiet_until();
        if let Some(until) = quiet_until.filter(|until| *until > Instant::now()) {
            return Err(LinearError::RateLimited(until - Instant::now()));
        }
        let response = self
            .http
            .post(&self.endpoint)
            .json(&json!({ "query": query, "variables": variables }))
            .send()
            .await
            .map_err(unreachable)?;
        let status = response.status();
        let wait = wait_time(response.headers());
        let body = response.bytes().await.map_err(unreachable)?;
        let answer: Option<Answer<T>> = serde_json::from_slice(&body).ok();

        let errors = answer.as_ref().map_or(&[][..], |answer| &answer.errors);
        if let Some(error) = failure(status, errors, wait) {
            if let LinearError::RateLimited(wait) = error {
                *self.quiet_until() = Some(Instant::now() + wait);
            }
            return Err(error);
        }
        answer
            .and_then(|answer| answer.data)
            .ok_or_else(|| LinearError::Unreachable("the answer made no sense".into()))
    }

    fn quiet_until(&self) -> MutexGuard<'_, Option<Instant>> {
        let quiet_until = self.quiet_until.lock();
        quiet_until.unwrap_or_else(PoisonError::into_inner)
    }
}

fn failure(status: StatusCode, errors: &[GraphqlError], wait: Duration) -> Option<LinearError> {
    let has = |wanted: &str| {
        let mut codes = errors
            .iter()
            .filter_map(|error| error.extensions.code.as_ref());
        codes.any(|code| code == wanted)
    };
    // Linear has used both 400 and 429 for this.
    if status == StatusCode::TOO_MANY_REQUESTS || has("RATELIMITED") {
        return Some(LinearError::RateLimited(wait));
    }
    if status == StatusCode::UNAUTHORIZED || has("AUTHENTICATION_ERROR") {
        return Some(LinearError::BadKey);
    }
    if status.is_server_error() || has("INTERNAL_SERVER_ERROR") {
        return Some(LinearError::Unreachable(format!("it answered {status}")));
    }
    // An answer can hold data and errors at once. Half of a change is not worth keeping.
    if let Some(error) = errors.first() {
        let message = error.extensions.user_presentable_message.as_ref();
        return Some(LinearError::Refused(
            message.unwrap_or(&error.message).clone(),
        ));
    }
    // Such as the sign-in page of a hotel network.
    (!status.is_success()).then(|| LinearError::Unreachable(format!("it answered {status}")))
}

fn wait_time(headers: &HeaderMap) -> Duration {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.parse::<u64>().ok();
    let resets = [
        (
            "x-ratelimit-requests-remaining",
            "x-ratelimit-requests-reset",
        ),
        (
            "x-ratelimit-complexity-remaining",
            "x-ratelimit-complexity-reset",
        ),
    ];
    let until_reset = || {
        let used_up = resets.iter().find(|(left, _)| number(left) == Some(0))?;
        let reset = number(used_up.1)?;
        Some(Duration::from_millis(reset.saturating_sub(now())))
    };
    number(RETRY_AFTER.as_str())
        .map(Duration::from_secs)
        .or_else(until_reset)
        .unwrap_or(USUAL_WAIT)
        .clamp(Duration::from_secs(1), LONGEST_WAIT)
}

fn unreachable(error: reqwest::Error) -> LinearError {
    // The outer error only says that sending failed. The innermost says why.
    let mut cause: &dyn std::error::Error = &error;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    LinearError::Unreachable(cause.to_string())
}
