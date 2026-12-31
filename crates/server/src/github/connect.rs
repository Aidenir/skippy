//! Connects the follower to the database.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use skipper_protocol::{
    GitHubRepository, LimitReached, MergeBlocker, MergeFailure, MergeProgress, MergePullRequest,
    OutsideMerge, PullRequest, PullRequestId, PullRequestState, Service, ServiceId, ServiceState,
    TaskStatus, Timestamp, WorktreeState,
};
use tokio::time::{Instant, sleep, timeout, timeout_at};
use tracing::error;

use super::automatic::can_wait;
use super::follow::{Address, Followed, Follower, Round};
use super::gh::{Gh, Login, Problem};
use super::main_branch::main_branch_rule;
use super::merge::{Merge, merge_if};
use crate::runner::Server;
use crate::store::{Store, Tx, now};

/// How long the database has to be quiet before looking for something new to follow.
const GATHER: Duration = Duration::from_millis(500);
/// The account that this server uses, so that work and private things stay apart. It
/// starts as the active one of `gh` and never changes by itself.
const ACCOUNT: &str = "github_account";
/// How often to check that the login still works.
const ACCOUNT_CHECK_MS: u64 = 10 * 60 * 1000;
/// How often to look at the rules for the main branch.
const MAIN_BRANCH_CHECK_MS: u64 = 60 * 60 * 1000;
/// A merge must not come as a surprise long after the user asked for it.
const MERGE_PATIENCE_MS: u64 = 2 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct Settings {
    pub gh: Gh,
    /// The GitHub that the state of the connection is about.
    pub host: String,
    pub interval: Duration,
}

impl Settings {
    /// How long after a new commit all of its checks have appeared: two minutes, unless a
    /// test looks more often.
    fn checks_start(&self) -> Duration {
        self.interval * 2
    }
}

/// Follows and merges pull requests for as long as the server runs.
pub async fn connect(server: Arc<Server>) {
    let settings = &server.github;
    // Apart, so that a merge does not wait for a long round.
    tokio::join!(
        follow(&server, settings),
        carry_out_merges(&server, settings)
    );
}

async fn follow(server: &Server, settings: &Settings) {
    let mut changes = server.store.watch();
    let mut gh = settings.gh.clone();
    let mut follower = Follower::new(gh.clone());
    let mut account_at = 0;
    let mut branches_at = HashMap::new();
    let mut last: HashSet<Followed> = HashSet::new();
    let mut next = Instant::now();
    loop {
        changes.mark_unchanged();
        let followed = match server.store.read(|tx| tx.followed()) {
            Ok(followed) => followed,
            Err(error) => {
                error!("pull requests: {error:#}");
                sleep(settings.interval).await;
                continue;
            }
        };
        let has_new = followed.iter().any(|followed| !last.contains(followed));
        if has_new || Instant::now() >= next {
            next = Instant::now() + settings.interval;
            match with_account(server, settings).await {
                Ok(new) if new.login != gh.login => {
                    gh = new;
                    follower = Follower::new(gh.clone());
                    account_at = 0;
                    branches_at.clear();
                }
                Ok(_) => {}
                Err(error) => error!("the GitHub account: {error:#}"),
            }
            let round = follower.round(&followed, now()).await;
            last = followed.into_iter().collect();
            let result = save(server, settings, &gh, &round, &mut account_at).await;
            if let Err(error) = result {
                error!("pull requests: {error:#}");
            }
            if round.problem.is_none()
                && let Err(error) = look_at_main_branches(server, &gh, &mut branches_at).await
            {
                error!("the rules of main branches: {error:#}");
            }
        }
        // Agents change the database all the time, and rarely what to follow.
        if let Ok(Ok(())) = timeout_at(next, changes.changed()).await {
            sleep(GATHER).await;
        }
    }
}

/// Remembers the active account of `gh` the first time.
pub(crate) async fn with_account(server: &Server, settings: &Settings) -> Result<Gh> {
    let mut account = server.store.read(|tx| tx.meta(ACCOUNT))?;
    // Without a login there is nothing to remember yet. `save` says why.
    if account.is_none()
        && let Ok(active) = settings.gh.account(&settings.host).await
    {
        // The user may have chosen one in the meantime.
        account = Some(server.store.write(|tx| match tx.meta(ACCOUNT)? {
            Some(chosen) => Ok(chosen),
            None => tx.set_meta(ACCOUNT, &active).map(|()| active),
        })?);
    }
    let login = account.map(|account| Login {
        host: settings.host.clone(),
        account,
    });
    Ok(Gh {
        login,
        ..settings.gh.clone()
    })
}

/// Shows which account the server uses, or changes it. A running server notices at its
/// next look.
pub async fn choose_account(
    store: &Store,
    settings: &Settings,
    account: Option<String>,
) -> Result<Option<String>> {
    let Some(account) = account else {
        return store.read(|tx| tx.meta(ACCOUNT));
    };
    if settings.gh.has_outside_token(&settings.host) {
        bail!("a token for GitHub is set in the environment, and that decides the account");
    }
    let gh = Gh {
        login: Some(Login {
            host: settings.host.clone(),
            account: account.clone(),
        }),
        ..settings.gh.clone()
    };
    // Also gives the name as GitHub writes it.
    let account = match gh.account(&settings.host).await {
        Ok(account) => account,
        Err(problem) => bail!("{}", explain(&problem, Some(&account))),
    };
    store.write(|tx| tx.set_meta(ACCOUNT, &account))?;
    Ok(Some(account))
}

/// Says whose login did not work. `account` is missing for another GitHub.
fn explain(problem: &Problem, account: Option<&str>) -> String {
    match (problem, account) {
        (Problem::NotFound, Some(account)) => {
            format!("GitHub does not show it to {account}, the account that this server uses")
        }
        (Problem::NotSignedIn, Some(account)) => {
            format!("gh is not signed in as {account} on the server")
        }
        (Problem::SignInRejected, Some(account)) => {
            format!("GitHub does not accept the login of {account} on the server")
        }
        (Problem::Refused(message), Some(account)) => {
            format!("GitHub refused {account}: {message}")
        }
        _ => problem.to_string(),
    }
}

/// The account for this GitHub, if it is the one that the server's account is for.
fn account_for<'a>(gh: &'a Gh, host: &str) -> Option<&'a str> {
    let login = gh.login.as_ref().filter(|login| login.host == host)?;
    Some(&login.account)
}

async fn save(
    server: &Server,
    settings: &Settings,
    gh: &Gh,
    round: &Round,
    account_at: &mut Timestamp,
) -> Result<()> {
    server.store.write(|tx| tx.save_round(round, gh))?;

    let old = server.store.read(|tx| tx.service(ServiceId::GitHub))?;
    let is_due = now() >= *account_at + ACCOUNT_CHECK_MS;
    let lost_login = round.pull_requests.iter().any(|seen| {
        let is_here = seen.address.repository.host == settings.host;
        is_here
            && matches!(
                seen.problem,
                Some(Problem::NotSignedIn | Problem::SignInRejected)
            )
    });
    let result = match &round.problem {
        Some(problem) => Err(problem.clone()),
        None if is_due || lost_login || old.state != ServiceState::Connected => {
            *account_at = now();
            gh.account(&settings.host).await
        }
        None => return Ok(()),
    };
    let new = Service {
        id: ServiceId::GitHub,
        state: match &result {
            Ok(_) => ServiceState::Connected,
            Err(Problem::Missing) => ServiceState::NotInstalled,
            Err(Problem::NotSignedIn) => ServiceState::SignedOut,
            Err(Problem::Limited { until }) => ServiceState::LimitReached(LimitReached {
                until: Some(*until),
            }),
            Err(Problem::Unreachable(_)) => ServiceState::Unreachable,
            Err(Problem::SignInRejected | Problem::NotFound | Problem::Refused(_)) => {
                ServiceState::SignInRejected
            }
        },
        account: match &result {
            Ok(account) => Some(account.clone()),
            Err(problem) if problem.is_general() => old.account.clone(),
            Err(_) => account_for(gh, &settings.host).map(str::to_owned),
        },
    };
    if new != old {
        server.store.write(|tx| tx.put_service(&new))?;
    }
    Ok(())
}

/// Checks now and then whether GitHub protects the main branches.
async fn look_at_main_branches(
    server: &Server,
    gh: &Gh,
    looked: &mut HashMap<GitHubRepository, Timestamp>,
) -> Result<()> {
    looked.retain(|_, at| now() < *at + MAIN_BRANCH_CHECK_MS);
    for repository in server.store.read(|tx| tx.repositories())? {
        let Some(github) = &repository.github else {
            continue;
        };
        if looked.contains_key(github) {
            continue;
        }
        // Tried again in the next round, because the others would fail as well.
        let Ok(rule) = main_branch_rule(gh, github).await else {
            return Ok(());
        };
        looked.insert(github.clone(), now());
        server.store.write(|tx| {
            for mut known in tx.repositories()? {
                if known.github.as_ref() == Some(github) && known.main_branch != Some(rule) {
                    known.main_branch = Some(rule);
                    tx.put_repository(&known)?;
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

async fn carry_out_merges(server: &Server, settings: &Settings) {
    let mut changes = server.store.watch();
    // What Skipper wanted to merge by itself and could not, and when to look again.
    let mut later: HashMap<PullRequestId, Timestamp> = HashMap::new();
    loop {
        changes.mark_unchanged();
        let result = match start_allowed_merges(server, settings, &mut later) {
            Ok(()) => merge_all(server, settings, &mut later).await,
            error => error,
        };
        if let Err(error) = result {
            error!("merging: {error:#}");
            sleep(Duration::from_secs(5)).await;
            continue;
        }
        // Also without a change, because time alone can make one ready.
        if let Ok(Err(_)) = timeout(settings.interval, changes.changed()).await {
            return;
        }
    }
}

/// Asks for the merges that the user has allowed for good and that are ready.
fn start_allowed_merges(
    server: &Server,
    settings: &Settings,
    later: &mut HashMap<PullRequestId, Timestamp>,
) -> Result<()> {
    later.retain(|_, at| now() < *at);
    let is_due = |merge: &MergePullRequest| !later.contains_key(&merge.pull_request_id);
    // Agents change the database all the time, so writing waits until there is a reason.
    if !server
        .store
        .read(|tx| tx.allowed_merges(settings.checks_start()))?
        .iter()
        .any(is_due)
    {
        return Ok(());
    }
    server.store.write(|tx| {
        for merge in tx
            .allowed_merges(settings.checks_start())?
            .into_iter()
            .filter(is_due)
        {
            if let Some(pull) = tx.pull_request(&merge.pull_request_id)? {
                tx.request_merge(pull, &merge, true)?;
            }
        }
        Ok(())
    })
}

/// A merge that was asked for.
struct Asked {
    at: Timestamp,
    merge: MergePullRequest,
    /// By Skipper itself, because the user has allowed that for good.
    is_automatic: bool,
}

async fn merge_all(
    server: &Server,
    settings: &Settings,
    later: &mut HashMap<PullRequestId, Timestamp>,
) -> Result<()> {
    let merges = server.store.read(|tx| tx.merges())?;
    if merges.is_empty() {
        return Ok(());
    }
    let gh = with_account(server, settings).await?;
    for asked in merges {
        merge_one(server, settings, &gh, &asked, later).await?;
    }
    Ok(())
}

async fn merge_one(
    server: &Server,
    settings: &Settings,
    gh: &Gh,
    asked: &Asked,
    later: &mut HashMap<PullRequestId, Timestamp>,
) -> Result<()> {
    let command = &asked.merge;
    let id = &command.pull_request_id;
    let is_late = now() > asked.at + MERGE_PATIENCE_MS;
    if is_late && !asked.is_automatic {
        let message = "The server was stopped before it could merge. Try again.";
        return server
            .store
            .write(|tx| tx.merge_ended(command, Some(message.into())));
    }
    let started = server.store.write(|tx| {
        // The user can have taken it back, or given the agent more to do.
        if asked.is_automatic
            && (is_late || !tx.is_still_allowed(command, settings.checks_start())?)
        {
            tx.drop_merge(id)?;
            return Ok(None);
        }
        let Some(pull) = tx.pull_request(id)? else {
            return Ok(None);
        };
        // Saved first, because it can go through without Skipper hearing of it.
        let earlier = tx.tried_commit(id)?;
        tx.set_tried_commit(id, Some(&command.commit))?;
        Ok(Some((pull, earlier)))
    })?;
    let Some((pull, earlier)) = started else {
        return Ok(());
    };
    let address = Address {
        repository: pull.repository,
        number: pull.number,
    };
    let known = pull.details.map(|details| details.blockers);
    let known = known.unwrap_or_default();
    // GitHub can take a while to say whether it is ready.
    let is_wanted = || {
        let allowed = || {
            server
                .store
                .read(|tx| tx.is_still_allowed(command, settings.checks_start()))
        };
        !asked.is_automatic || allowed().unwrap_or(false)
    };
    let (commit, method) = (&command.commit, command.method);
    let result = merge_if(gh, &address, &known, commit, method, is_wanted).await;
    let tried = match &result {
        Ok(Merge::Merged | Merge::Unconfirmed(_)) => Some(command.commit.clone()),
        // This try changed nothing, but an earlier one can still have worked.
        Err(_) => earlier,
        Ok(_) => None,
    };
    let waits = asked.is_automatic && can_wait(&result);
    if waits {
        let mut next = now() + settings.interval.as_millis() as Timestamp;
        if let Err(Problem::Limited { until }) = &result {
            next = next.max(*until);
        }
        later.insert(id.clone(), next);
    }
    let failure = why_not(result, account_for(gh, &address.repository.host));
    server.store.write(|tx| {
        tx.set_tried_commit(id, tried.as_deref())?;
        if waits {
            return tx.drop_merge(id);
        }
        if asked.is_automatic && failure.is_some() {
            tx.set_refused_commit(command)?;
        }
        tx.merge_ended(command, failure)
    })
}

/// Returns nothing when it was merged.
fn why_not(result: Result<Merge, Problem>, account: Option<&str>) -> Option<String> {
    let message = match result {
        Ok(Merge::Merged) => return None,
        Ok(Merge::Closed) => "It was closed on GitHub.".into(),
        Ok(Merge::Unwanted) => "Merging is no longer allowed.".into(),
        Ok(Merge::Outdated) => "There are newer commits than the one you saw.".into(),
        Ok(Merge::NotReady(blockers)) => {
            let reasons: Vec<&str> = blockers.into_iter().map(describe).collect();
            format!("It cannot be merged yet: {}.", reasons.join(", "))
        }
        Ok(Merge::Unconfirmed(detail)) => {
            format!("GitHub did not confirm the merge. Check it before you try again. {detail}")
        }
        Err(problem) => format!("{}.", explain(&problem, account)),
    };
    Some(message)
}

fn describe(blocker: MergeBlocker) -> &'static str {
    match blocker {
        MergeBlocker::Draft => "it is a draft",
        MergeBlocker::ChecksNotStarted => "its checks have not started",
        MergeBlocker::ChecksRunning => "its checks are still running",
        MergeBlocker::ChecksFailed => "a check failed",
        MergeBlocker::ChangesRequested => "a reviewer asked for changes",
        MergeBlocker::ReviewNeeded => "it needs a review",
        MergeBlocker::OpenComments => "it has open comments",
        MergeBlocker::Conflicts => "it has conflicts",
        MergeBlocker::BehindTarget => "it needs the latest changes of its target branch",
        MergeBlocker::OtherRule => "a rule on GitHub is in the way",
        MergeBlocker::Unknown => "GitHub is still checking whether it can be",
        MergeBlocker::FromOutside => "it comes from someone else's copy of the repository",
    }
}

impl Tx<'_> {
    /// The pull requests of tasks, and the branches where more can appear.
    fn followed(&self) -> Result<Vec<Followed>> {
        let mut followed = Vec::new();
        for pull in self.pull_requests()? {
            let state = pull.details.as_ref().map(|details| details.state);
            let is_over = match (state, &pull.task_id) {
                (Some(PullRequestState::Merged), _) => true,
                // It can be opened again for as long as the task goes on.
                (Some(PullRequestState::Closed), Some(task)) => self.is_finished(task)?,
                _ => false,
            };
            if !is_over && !self.is_archived(&pull.project_id)? {
                followed.push(Followed::PullRequest(Address {
                    repository: pull.repository,
                    number: pull.number,
                }));
            }
        }
        for worktree in self.worktrees()? {
            let is_there = matches!(
                worktree.state,
                WorktreeState::Ready | WorktreeState::Kept(_)
            );
            let Some(task) = &worktree.task_id else {
                continue;
            };
            let repository = self.repository(&worktree.repository_id)?;
            if let Some(github) = repository.and_then(|repository| repository.github)
                && is_there
                && !self.is_finished(task)?
                && !self.is_archived(&worktree.project_id)?
            {
                followed.push(Followed::Branch {
                    repository: github,
                    name: worktree.branch,
                    since: worktree.created_at,
                });
            }
        }
        Ok(followed)
    }

    pub(super) fn is_finished(&self, task: &skipper_protocol::TaskId) -> Result<bool> {
        let task = self.task(task)?;
        Ok(task.is_none_or(|task| matches!(task.status, TaskStatus::Done | TaskStatus::Canceled)))
    }

    pub(super) fn is_archived(&self, project: &skipper_protocol::ProjectId) -> Result<bool> {
        Ok(self
            .project(project)?
            .is_none_or(|project| project.archived))
    }

    fn save_round(&self, round: &Round, gh: &Gh) -> Result<()> {
        for found in &round.found {
            let Followed::Branch {
                repository, name, ..
            } = &found.followed
            else {
                continue;
            };
            for address in &found.addresses {
                // An agent may have registered it for another task.
                if self
                    .known_pull_request(&address.repository, address.number)?
                    .is_none()
                    && let Some(task) = self.task_of_branch(repository, name)?
                {
                    self.link_pull_request(&task, address.repository.clone(), address.number)?;
                }
            }
        }
        for seen in &round.pull_requests {
            let address = &seen.address;
            let Some(old) = self.known_pull_request(&address.repository, address.number)? else {
                continue;
            };
            let state = old.details.as_ref().map(|details| details.state);
            if state == Some(PullRequestState::Merged) {
                // Skipper merged it while this round was reading.
                continue;
            }
            let mut new = old.clone();
            if let Some(details) = &seen.details {
                new.details = Some(details.clone());
                self.save_for_merging(&old.id, seen)?;
                let is_same = (old.details.as_ref()).is_some_and(|it| it.commit == details.commit);
                let has_failed = matches!(old.merge, Some(MergeProgress::Failed(_)));
                if details.state == PullRequestState::Merged || (has_failed && !is_same) {
                    new.merge = None;
                }
                if let Some(merged) = &seen.merged
                    && self.is_outside_merge(&old, &details.commit, merged)?
                {
                    new.outside_merge = Some(merged.clone());
                }
            }
            let account = account_for(gh, &address.repository.host);
            let problem = seen.problem.as_ref();
            new.problem = problem.map(|problem| format!("{}.", explain(problem, account)));
            if new != old {
                new.updated_at = self.now;
                self.put_pull_request(&new)?;
            }
        }
        Ok(())
    }

    /// Whether a pull request that turns out to be merged was not merged by Skipper.
    fn is_outside_merge(
        &self,
        old: &PullRequest,
        commit: &str,
        merged: &OutsideMerge,
    ) -> Result<bool> {
        if old.merge == Some(MergeProgress::Requested)
            || self.tried_commit(&old.id)?.as_deref() == Some(commit)
        {
            return Ok(false);
        }
        // The user can also add one that was merged long ago.
        let task = match &old.task_id {
            Some(task) => self.task(task)?,
            None => None,
        };
        let is_old = task.is_some_and(|task| merged.at < task.created_at);
        Ok(old.details.is_some() || !is_old)
    }

    fn merges(&self) -> Result<Vec<Asked>> {
        let mut statement = self
            .sql
            .prepare_cached("SELECT at, command, automatic FROM merges ORDER BY at")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get(2)?))
        })?;
        rows.map(|row| {
            let (at, command, is_automatic) = row?;
            Ok(Asked {
                at: at as Timestamp,
                merge: serde_json::from_str(&command)?,
                is_automatic,
            })
        })
        .collect()
    }

    /// Forgets a merge that Skipper wanted to do by itself, as if it had not begun.
    fn drop_merge(&self, id: &PullRequestId) -> Result<()> {
        self.run("DELETE FROM merges WHERE pull_request_id = ?1", [&id.0])?;
        if let Some(mut pull) = self.pull_request(id)? {
            pull.merge = None;
            pull.updated_at = self.now;
            self.put_pull_request(&pull)?;
        }
        Ok(())
    }

    fn merge_ended(&self, command: &MergePullRequest, failure: Option<String>) -> Result<()> {
        let id = &command.pull_request_id;
        self.run("DELETE FROM merges WHERE pull_request_id = ?1", [&id.0])?;
        let Some(mut pull) = self.pull_request(id)? else {
            return Ok(());
        };
        let is_merged = |state| state == PullRequestState::Merged;
        let was_merged = (pull.details.as_ref()).is_some_and(|details| is_merged(details.state));
        pull.merge = match failure {
            Some(message) if !was_merged => Some(MergeProgress::Failed(MergeFailure { message })),
            _ => {
                if let Some(details) = &mut pull.details {
                    details.state = PullRequestState::Merged;
                    details.blockers.clear();
                }
                None
            }
        };
        pull.updated_at = self.now;
        self.put_pull_request(&pull)
    }
}
