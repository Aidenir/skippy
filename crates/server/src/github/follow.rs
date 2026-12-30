//! Looks for changes with requests that cost nothing when there are none, and reads a
//! pull request in full only when there is one.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use skipper_protocol::Timestamp;

use super::gh::{Gh, Problem};
use super::read::read;
use super::{Followed, PullRequest, PullRequestId, Repository, State};

const MINUTE_MS: u64 = 60 * 1000;
/// Checks appear a moment after a push. Until then it would look as if there are none.
const CHECKS_START_MS: u64 = 2 * MINUTE_MS;
/// For the few changes that the free requests do not show.
const FULL_READ_MS: u64 = 10 * MINUTE_MS;
/// GitHub can answer a full read with slightly old data, so a change is read twice.
const READS_PER_CHANGE: u8 = 2;
const PAGE: &str = "100";
const LONGEST_WAIT_MS: u64 = 60 * MINUTE_MS;

/// Remembers what GitHub said last. After a restart it reads everything once.
pub struct Follower {
    gh: Gh,
    branches: BTreeMap<Followed, Branch>,
    pull_requests: BTreeMap<PullRequestId, Watch>,
    limits_in_a_row: u32,
    wait_until: Timestamp,
}

/// What is known after a round. What could not be read is as it was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    /// Why nothing at all can be read right now.
    pub problem: Option<Problem>,
    pub found: Vec<Found>,
    pub pull_requests: Vec<Seen>,
}

/// The pull requests that one `Followed` leads to, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub followed: Followed,
    pub ids: Vec<PullRequestId>,
    pub problem: Option<Problem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub id: PullRequestId,
    /// Missing until it has been read once.
    pub pull_request: Option<PullRequest>,
    pub problem: Option<Problem>,
}

#[derive(Default)]
struct Branch {
    etag: Option<String>,
    ids: Vec<PullRequestId>,
    problem: Option<Problem>,
}

#[derive(Default)]
struct Watch {
    etag: Option<String>,
    checks: Marked,
    statuses: Marked,
    commit: String,
    commit_since: Timestamp,
    reads_due: u8,
    read_at: Timestamp,
    is_unsettled: bool,
    pull_request: Option<PullRequest>,
    problem: Option<Problem>,
}

/// One list of checks on GitHub.
#[derive(Default)]
struct Marked {
    etag: Option<String>,
    /// The mark covers only the first page.
    has_more: bool,
}

impl Follower {
    pub fn new(gh: Gh) -> Self {
        Self {
            gh,
            branches: BTreeMap::new(),
            pull_requests: BTreeMap::new(),
            limits_in_a_row: 0,
            wait_until: 0,
        }
    }

    /// Call this about once a minute with everything to follow. It makes one request at
    /// a time, as GitHub asks for.
    pub async fn round(&mut self, followed: &[Followed], now: Timestamp) -> Round {
        let followed: BTreeSet<&Followed> = followed.iter().collect();
        self.branches.retain(|branch, _| followed.contains(branch));
        let problem = if now < self.wait_until {
            Some(Problem::Limited {
                until: self.wait_until,
            })
        } else {
            let problem = self.look(&followed, now).await.err();
            if !matches!(problem, Some(Problem::Limited { .. })) {
                self.limits_in_a_row = 0;
            }
            problem
        };
        let ids = self.ids(&followed);
        self.pull_requests.retain(|id, _| ids.contains(id));
        Round {
            problem,
            found: followed
                .iter()
                .map(|followed| self.found(followed))
                .collect(),
            pull_requests: ids
                .into_iter()
                .map(|id| {
                    let watch = self.pull_requests.get(&id);
                    Seen {
                        pull_request: watch.and_then(|watch| watch.pull_request.clone()),
                        problem: watch.and_then(|watch| watch.problem.clone()),
                        id,
                    }
                })
                .collect(),
        }
    }

    fn found(&self, followed: &Followed) -> Found {
        let (ids, problem) = match (followed, self.branches.get(followed)) {
            (Followed::PullRequest(id), _) => (vec![id.clone()], None),
            (_, Some(branch)) => (branch.ids.clone(), branch.problem.clone()),
            (_, None) => Default::default(),
        };
        Found {
            followed: followed.clone(),
            ids,
            problem,
        }
    }

    fn ids(&self, followed: &BTreeSet<&Followed>) -> BTreeSet<PullRequestId> {
        let found = followed.iter().map(|followed| self.found(followed));
        found.flat_map(|found| found.ids).collect()
    }

    async fn look(
        &mut self,
        followed: &BTreeSet<&Followed>,
        now: Timestamp,
    ) -> Result<(), Problem> {
        let mut lost = None;
        for followed in followed {
            if matches!(followed, Followed::PullRequest(_)) {
                continue;
            }
            // Taken out, so that `note` can use the rest.
            let mut branch = self.branches.remove(*followed).unwrap_or_default();
            let result = branch.look(&self.gh, followed).await;
            let noted = self.note(result, now, &mut lost);
            if let Ok(problem) = &noted {
                branch.problem = problem.clone();
            }
            self.branches.insert((*followed).clone(), branch);
            noted?;
        }
        for id in self.ids(followed) {
            let mut watch = self.pull_requests.remove(&id).unwrap_or_default();
            let result = watch.look(&self.gh, &id, now).await;
            let noted = self.note(result, now, &mut lost);
            if let Ok(problem) = &noted {
                watch.problem = problem.clone();
            }
            self.pull_requests.insert(id, watch);
            noted?;
        }
        match lost {
            Some(problem) => Err(problem),
            None => Ok(()),
        }
    }

    /// Returns a problem that concerns only this one, and fails if there is no point in
    /// asking for the others.
    fn note(
        &mut self,
        result: Result<(), Problem>,
        now: Timestamp,
        lost: &mut Option<Problem>,
    ) -> Result<Option<Problem>, Problem> {
        match result {
            Ok(()) => Ok(None),
            Err(Problem::Limited { until }) => {
                // Waits longer each time, or GitHub may block the user.
                let wait = (MINUTE_MS << self.limits_in_a_row.min(6)).min(LONGEST_WAIT_MS);
                self.limits_in_a_row += 1;
                self.wait_until = until.max(now + wait);
                Err(Problem::Limited {
                    until: self.wait_until,
                })
            }
            // GitHub sometimes fails for one and not for others. Twice is enough.
            Err(problem @ Problem::Unreachable(_)) if lost.is_none() => {
                *lost = Some(problem);
                Ok(None)
            }
            Err(problem) if problem.is_general() => Err(problem),
            Err(problem) => Ok(Some(problem)),
        }
    }
}

impl Branch {
    async fn look(&mut self, gh: &Gh, followed: &Followed) -> Result<(), Problem> {
        let Followed::Branch {
            repository,
            owner,
            name,
            since,
        } = followed
        else {
            return Ok(());
        };
        let parameters = [
            ("head", &*format!("{owner}:{name}")),
            ("state", "all"),
            ("sort", "created"),
            ("direction", "desc"),
            ("per_page", PAGE),
        ];
        let path = path(repository, "pulls");
        let reply = gh
            .get(&repository.host, &path, &parameters, self.etag.as_deref())
            .await?;
        let Some(reply) = reply else { return Ok(()) };
        self.ids = reply
            .body
            .as_array()
            .into_iter()
            .flatten()
            .filter(|it| time(it, "created_at") >= *since)
            .filter_map(|it| {
                Some(PullRequestId {
                    repository: repository.clone(),
                    number: it["number"].as_u64()?,
                })
            })
            .collect();
        self.ids.sort();
        self.etag = reply.etag;
        Ok(())
    }
}

impl Watch {
    async fn look(&mut self, gh: &Gh, id: &PullRequestId, now: Timestamp) -> Result<(), Problem> {
        let state = self.pull_request.as_ref().map(|it| it.state);
        if state == Some(State::Merged) && self.reads_due == 0 {
            return Ok(());
        }
        let repository = &id.repository;
        let pull = path(repository, &format!("pulls/{}", id.number));
        let reply = gh
            .get(&repository.host, &pull, &[], self.etag.as_deref())
            .await?;
        let mut is_open = state != Some(State::Closed);
        if let Some(reply) = reply {
            is_open = reply.body["state"] == "open";
            let commit = reply.body["head"]["sha"].as_str().unwrap_or_default();
            if commit != self.commit {
                // GitHub does not say when the push was, but it was no later than this.
                self.commit_since = match self.pull_request {
                    Some(_) => now,
                    None => time(&reply.body, "updated_at"),
                };
                self.commit = commit.to_owned();
                self.checks = Marked::default();
                self.statuses = Marked::default();
            }
            // Noted before the mark is kept, so a failed read is made up for later.
            self.reads_due = READS_PER_CHANGE;
            self.etag = reply.etag;
        }
        if is_open {
            let lists = [
                (&mut self.checks, "check-runs"),
                (&mut self.statuses, "status"),
            ];
            for (list, name) in lists {
                let path = path(repository, &format!("commits/{}/{name}", self.commit));
                if list.has_changed(gh, &repository.host, &path).await? {
                    self.reads_due = READS_PER_CHANGE;
                }
            }
        }
        let is_due = self.reads_due > 0
            || (is_open && (self.is_unsettled || now >= self.read_at + FULL_READ_MS));
        if is_due {
            let had_time = now >= self.commit_since + CHECKS_START_MS;
            let had_time = had_time.then_some(self.commit.as_str());
            let reading = read(gh, id, had_time).await?;
            self.pull_request = Some(reading.pull_request);
            self.is_unsettled = reading.is_unsettled;
            self.read_at = now;
            self.reads_due = self.reads_due.saturating_sub(1);
        }
        Ok(())
    }
}

impl Marked {
    async fn has_changed(&mut self, gh: &Gh, host: &str, path: &str) -> Result<bool, Problem> {
        let parameters = [("per_page", PAGE)];
        let reply = gh
            .get(host, path, &parameters, self.etag.as_deref())
            .await?;
        let Some(reply) = reply else {
            return Ok(self.has_more);
        };
        self.has_more = reply.body["total_count"].as_u64() > PAGE.parse().ok();
        self.etag = reply.etag;
        Ok(true)
    }
}

fn path(repository: &Repository, rest: &str) -> String {
    format!("/repos/{}/{}/{rest}", repository.owner, repository.name)
}

fn time(pull_request: &Value, name: &str) -> Timestamp {
    let text = pull_request[name].as_str();
    text.and_then(parse_time).unwrap_or_default()
}

/// Reads GitHub's times, such as `2026-12-30T19:32:22Z`.
fn parse_time(text: &str) -> Option<Timestamp> {
    let numbers: Vec<u64> = text
        .trim_end_matches('Z')
        .split(['-', 'T', ':'])
        .map(|number| number.parse().ok())
        .collect::<Option<_>>()?;
    let [year, month, day, hour, minute, second] = numbers[..] else {
        return None;
    };
    // Counts years from March, so that a leap day comes last.
    let (year, month) = match month {
        1..=2 => (year.checked_sub(1)?, month + 9),
        3..=12 => (year, month - 3),
        _ => return None,
    };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    let days = days.checked_sub(719_469)?;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

#[cfg(test)]
mod tests {
    use super::parse_time;

    #[test]
    fn reads_times() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2024-02-29T23:59:59Z"), Some(1_709_251_199_000));
        assert_eq!(parse_time("2026-12-30T19:32:22Z"), Some(1_798_659_142_000));
        assert_eq!(parse_time("yesterday"), None);
    }
}
