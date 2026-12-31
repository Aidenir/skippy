//! Reads everything about one pull request, and works out what stands in its way.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};
use skipper_protocol::{
    Check, CheckStatus, MergeBlocker, MergeMethod, OutsideMerge, PullRequestDetails,
    PullRequestState, ReviewComment,
};

use super::follow::{Address, parse_time};
use super::gh::{Gh, Problem};

const QUERY: &str = include_str!("pull_request.graphql");

pub(super) struct Reading {
    pub details: PullRequestDetails,
    /// By whom and when, once it is.
    pub merged: Option<OutsideMerge>,
    /// Whether the account that was used to read it opened it.
    pub opened_by_user: bool,
    /// It can change without any sign of it in the requests that cost nothing.
    pub is_unsettled: bool,
}

/// `had_time` is the commit whose checks had the time to start, if they did.
pub(super) async fn read(
    gh: &Gh,
    address: &Address,
    had_time: Option<&str>,
) -> Result<Reading, Problem> {
    let repository = &address.repository;
    let (owner, name) = repository.name.split_once('/').ok_or(Problem::NotFound)?;
    let mut variables = json!({ "owner": owner, "name": name, "number": address.number });
    let mut found: Option<(RepositoryNode, PullRequestNode)> = None;
    loop {
        let mut data = gh
            .graphql(&repository.host, QUERY, variables.clone())
            .await?;
        let mut node: RepositoryNode = parse(data["repository"].take())?;
        let mut page = node.pull_request.take().ok_or(Problem::NotFound)?;
        let threads = Some(&page.review_threads.page_info);
        let checks = page.status_check_rollup.as_ref();
        let checks = checks.map(|rollup| &rollup.contexts.page_info);
        let mut has_more = false;
        for (name, list) in [("threads", threads), ("checks", checks)] {
            // Asking for what follows the end gives nothing, so a list that is done
            // stays as it is while the other one goes on.
            if let Some(PageInfo {
                end_cursor: Some(end),
                has_next_page,
            }) = list
            {
                variables[name] = json!(end);
                has_more |= has_next_page;
            }
        }
        if let Some((_, earlier)) = found.take() {
            // Pages of two different commits do not belong together.
            if earlier.head_ref_oid == page.head_ref_oid {
                page.add_earlier(earlier);
            } else {
                variables["threads"] = Value::Null;
                variables["checks"] = Value::Null;
                continue;
            }
        }
        if !has_more {
            // It can be a newer commit than the caller knows of.
            let is_new_commit = had_time != Some(&page.head_ref_oid);
            return Ok(node.into_reading(page, is_new_commit));
        }
        found = Some((node, page));
    }
}

fn parse<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T, Problem> {
    if value.is_null() {
        return Err(Problem::NotFound);
    }
    serde_json::from_value(value)
        .map_err(|error| Problem::Refused(format!("its answer has changed: {error}")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryNode {
    viewer_default_merge_method: String,
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
    rebase_merge_allowed: bool,
    pull_request: Option<PullRequestNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestNode {
    title: String,
    state: String,
    merged_at: Option<String>,
    merged_by: Option<Person>,
    is_draft: bool,
    author: Option<Person>,
    is_cross_repository: bool,
    viewer_did_author: bool,
    /// Missing when it was deleted, or when the user may not see it.
    head_repository: Option<HeadRepository>,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
    mergeable: String,
    merge_state_status: String,
    review_decision: Option<String>,
    review_requests: Count,
    latest_opinionated_reviews: Option<Nodes<Review>>,
    review_threads: Page<Thread>,
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Person {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadRepository {
    viewer_permission: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Count {
    total_count: u64,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<T> {
    page_info: PageInfo,
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
struct Review {
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    is_resolved: bool,
    path: String,
    line: Option<u32>,
    comments: Nodes<Comment>,
}

#[derive(Deserialize)]
struct Comment {
    author: Option<Author>,
    body: String,
    url: String,
}

#[derive(Deserialize)]
struct Author {
    #[serde(rename = "__typename")]
    kind: String,
    login: String,
}

#[derive(Deserialize)]
struct Rollup {
    contexts: Page<Context>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename", rename_all_fields = "camelCase")]
enum Context {
    CheckRun {
        name: String,
        status: String,
        conclusion: Option<String>,
        started_at: Option<String>,
        completed_at: Option<String>,
        url: String,
        is_required: bool,
        check_suite: Suite,
    },
    StatusContext {
        context: String,
        state: String,
        target_url: Option<String>,
        is_required: bool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Suite {
    status: String,
    app: Option<App>,
    workflow_run: Option<WorkflowRun>,
}

#[derive(Deserialize)]
struct App {
    slug: String,
}

#[derive(Deserialize)]
struct WorkflowRun {
    event: String,
    workflow: Workflow,
}

#[derive(Deserialize)]
struct Workflow {
    id: String,
}

impl PullRequestNode {
    fn add_earlier(&mut self, mut earlier: Self) {
        earlier
            .review_threads
            .nodes
            .append(&mut self.review_threads.nodes);
        self.review_threads.nodes = earlier.review_threads.nodes;
        if let (Some(rollup), Some(mut earlier)) =
            (&mut self.status_check_rollup, earlier.status_check_rollup)
        {
            earlier.contexts.nodes.append(&mut rollup.contexts.nodes);
            rollup.contexts.nodes = earlier.contexts.nodes;
        }
    }

    /// Whether someone else decides what is in it. Anyone can open a pull request in a
    /// public repository, also from a copy that the user cannot change.
    fn is_from_outside(&self) -> bool {
        let permission = self.head_repository.as_ref();
        let permission = permission.and_then(|head| head.viewer_permission.as_deref());
        let is_own =
            self.viewer_did_author && matches!(permission, Some("ADMIN" | "MAINTAIN" | "WRITE"));
        self.is_cross_repository && !is_own
    }

    /// Who reviewed what decides, also where the repository has no rule about reviews.
    fn review_blocker(&self) -> Option<MergeBlocker> {
        let reviews = self.latest_opinionated_reviews.as_ref();
        let has = |state: &str| {
            reviews.is_some_and(|reviews| reviews.nodes.iter().any(|it| it.state == state))
        };
        match self.review_decision.as_deref() {
            Some("APPROVED") => None,
            Some("CHANGES_REQUESTED") => Some(MergeBlocker::ChangesRequested),
            _ if has("CHANGES_REQUESTED") => Some(MergeBlocker::ChangesRequested),
            Some(_) => Some(MergeBlocker::ReviewNeeded),
            None if self.review_requests.total_count > 0 && !has("APPROVED") => {
                Some(MergeBlocker::ReviewNeeded)
            }
            None => None,
        }
    }
}

impl RepositoryNode {
    fn into_reading(self, node: PullRequestNode, is_new_commit: bool) -> Reading {
        let state = match node.state.as_str() {
            "MERGED" => PullRequestState::Merged,
            "CLOSED" => PullRequestState::Closed,
            _ => PullRequestState::Open,
        };
        let merge_methods = self.merge_methods();
        let review = node.review_blocker();
        // GitHub's own name for people who deleted their account.
        let author = node.author.as_ref();
        let author = author.map_or("ghost", |author| &author.login);
        let opened_by_user = node.viewer_did_author;
        let outsider = node.is_from_outside().then(|| author.to_owned());
        let contexts = node
            .status_check_rollup
            .map(|rollup| rollup.contexts.nodes)
            .unwrap_or_default();
        let (checks, more_to_come) = checks(contexts);
        let open_comments: Vec<ReviewComment> = node
            .review_threads
            .nodes
            .into_iter()
            .filter(|thread| !thread.is_resolved)
            .filter_map(Thread::into_comment)
            .collect();

        let any = |state| checks.iter().any(|check| check.status == state);
        let conflicts = node.mergeable == "CONFLICTING" || node.merge_state_status == "DIRTY";
        let undecided =
            !conflicts && (node.mergeable == "UNKNOWN" || node.merge_state_status == "UNKNOWN");
        let mut blockers = Vec::new();
        if state == PullRequestState::Open {
            let reasons = [
                (node.is_draft, MergeBlocker::Draft),
                (conflicts, MergeBlocker::Conflicts),
                (
                    node.merge_state_status == "BEHIND",
                    MergeBlocker::BehindTarget,
                ),
                (
                    checks.is_empty() && is_new_commit,
                    MergeBlocker::ChecksNotStarted,
                ),
                (
                    any(CheckStatus::Running) || more_to_come,
                    MergeBlocker::ChecksRunning,
                ),
                (any(CheckStatus::Failed), MergeBlocker::ChecksFailed),
                (!open_comments.is_empty(), MergeBlocker::OpenComments),
                (undecided, MergeBlocker::Unknown),
            ];
            blockers.extend(reasons.iter().filter(|(is_so, _)| *is_so).map(|it| it.1));
            blockers.extend(review);
            if node.merge_state_status == "BLOCKED" && blockers.is_empty() {
                blockers.push(MergeBlocker::OtherRule);
            }
            // The user might take it for the work of their own agents, so merging it is left
            // to GitHub's website.
            if outsider.is_some() {
                blockers.push(MergeBlocker::FromOutside);
            }
        }
        let is_unsettled = state == PullRequestState::Open
            && (undecided
                || more_to_come
                || !open_comments.is_empty()
                || blockers.contains(&MergeBlocker::ChecksNotStarted));
        let merged_at = node.merged_at.as_deref().and_then(parse_time);
        Reading {
            merged: merged_at.map(|at| OutsideMerge {
                account: node.merged_by.map(|by| by.login),
                at,
            }),
            details: PullRequestDetails {
                title: node.title,
                state,
                draft: node.is_draft,
                outsider,
                branch: node.head_ref_name,
                target_branch: node.base_ref_name,
                commit: node.head_ref_oid,
                checks,
                open_comments,
                blockers,
                default_merge_method: merge_methods.first().copied(),
                merge_methods,
            },
            opened_by_user,
            is_unsettled,
        }
    }

    fn merge_methods(&self) -> Vec<MergeMethod> {
        let usual = match self.viewer_default_merge_method.as_str() {
            "SQUASH" => MergeMethod::Squash,
            "REBASE" => MergeMethod::Rebase,
            _ => MergeMethod::Merge,
        };
        let mut methods: Vec<MergeMethod> = [
            (self.merge_commit_allowed, MergeMethod::Merge),
            (self.squash_merge_allowed, MergeMethod::Squash),
            (self.rebase_merge_allowed, MergeMethod::Rebase),
        ]
        .into_iter()
        .filter(|(is_allowed, _)| *is_allowed)
        .map(|(_, method)| method)
        .collect();
        methods.sort_by_key(|method| *method != usual);
        methods
    }
}

impl Thread {
    fn into_comment(self) -> Option<ReviewComment> {
        let comment = self.comments.nodes.into_iter().next()?;
        // Only people can be asked about, and an app can have the name of a person. The
        // follower finds out whether this person really can.
        let is_person = comment.author.as_ref().is_some_and(|it| it.kind == "User");
        Some(ReviewComment {
            author_can_push: is_person,
            // GitHub's own name for people who deleted their account.
            author: comment.author.map_or("ghost".into(), |author| author.login),
            text: comment.body,
            path: Some(self.path),
            line: self.line,
            url: comment.url,
        })
    }
}

/// What tells two checks with the same name apart.
#[derive(PartialEq, Eq, Hash)]
enum Source {
    CheckRun {
        app: Option<String>,
        workflow: String,
        event: String,
        name: String,
    },
    Status(String),
}

/// The latest run of each check, and whether a workflow has more to start. A job that
/// waits for another one is not in the list until that one is done.
fn checks(contexts: Vec<Context>) -> (Vec<Check>, bool) {
    let mut checks: Vec<(Check, Option<String>)> = Vec::new();
    let mut places: HashMap<Source, usize> = HashMap::new();
    let mut unfinished = false;
    for context in contexts {
        let (source, check, time) = match context {
            Context::CheckRun {
                name,
                status,
                conclusion,
                started_at,
                completed_at,
                url,
                is_required,
                check_suite,
            } => {
                let state = match (status.as_str(), conclusion.as_deref()) {
                    ("COMPLETED", Some("SUCCESS" | "NEUTRAL" | "SKIPPED")) => CheckStatus::Passed,
                    ("COMPLETED", _) => CheckStatus::Failed,
                    _ => CheckStatus::Running,
                };
                let (workflow, event) = match check_suite.workflow_run {
                    Some(run) => {
                        unfinished |= check_suite.status != "COMPLETED";
                        (run.workflow.id, run.event)
                    }
                    None => Default::default(),
                };
                let check = Check {
                    name: name.clone(),
                    status: state,
                    url: Some(url),
                    required: is_required,
                };
                let source = Source::CheckRun {
                    app: check_suite.app.map(|app| app.slug),
                    workflow,
                    event,
                    name,
                };
                // One that was cancelled early never started, but it did end.
                (source, check, started_at.or(completed_at))
            }
            Context::StatusContext {
                context,
                state,
                target_url,
                is_required,
            } => {
                let state = match state.as_str() {
                    "SUCCESS" => CheckStatus::Passed,
                    "PENDING" | "EXPECTED" => CheckStatus::Running,
                    _ => CheckStatus::Failed,
                };
                let check = Check {
                    name: context.clone(),
                    status: state,
                    url: target_url,
                    required: is_required,
                };
                (Source::Status(context), check, None)
            }
        };
        match places.get(&source) {
            Some(place) => {
                let (old, old_time) = &mut checks[*place];
                // One without a time is still waiting to start, so it is the newest.
                if time.is_none() || (old_time.is_some() && time > *old_time) {
                    *old = check;
                    *old_time = time;
                }
            }
            None => {
                places.insert(source, checks.len());
                checks.push((check, time));
            }
        }
    }
    let checks: Vec<Check> = checks.into_iter().map(|(check, _)| check).collect();
    let is_running = checks
        .iter()
        .any(|check| check.status == CheckStatus::Running);
    (checks, unfinished && !is_running)
}
