//! Follows and merges pull requests with the real `gh`, against a stand-in for GitHub.

#[path = "common/github.rs"]
mod stand_in;

use std::path::PathBuf;

use serde_json::json;
use skipper_protocol::{
    CheckStatus, MainBranchRule, MergeBlocker, MergeMethod, PullRequestDetails, PullRequestState,
};
use skipper_server::github::{
    Followed, Follower, Gh, Merge, Problem, main_branch_rule, merge, merge_if,
};
use stand_in::{CheckRun, Failure, Pull, StandIn, Thread, address, gh_with, repository};

const MINUTE: u64 = 60 * 1000;
/// 2026-12-30T10:00:00Z, when the stand-in's pull requests are opened.
const OPENED: u64 = 1_798_624_800_000;
/// Long enough after that for checks to have started.
const LATER: u64 = OPENED + 60 * MINUTE;

fn first() -> [Followed; 1] {
    [Followed::PullRequest(address(1))]
}

async fn look(follower: &mut Follower, now: u64) -> PullRequestDetails {
    let round = follower.round(&first(), now).await;
    assert_eq!(round.problem, None);
    let seen = &round.pull_requests[0];
    assert_eq!(seen.problem, None);
    seen.details.clone().unwrap()
}

fn is_ready(details: &PullRequestDetails) -> bool {
    details.state == PullRequestState::Open && details.blockers.is_empty()
}

/// What a new follower says about a pull request like this.
async fn blockers(change: impl FnOnce(&mut Pull)) -> Vec<MergeBlocker> {
    let github = StandIn::start();
    github.change(1, change);
    look(&mut Follower::new(github.gh.clone()), LATER)
        .await
        .blockers
}

#[tokio::test]
async fn reads_a_ready_pull_request() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let pull_request = look(&mut Follower::new(github.gh.clone()), LATER).await;
    assert!(is_ready(&pull_request));
    assert_eq!(pull_request.title, "Add a thing");
    assert_eq!(pull_request.branch, "topic");
    assert_eq!(pull_request.target_branch, "main");
    assert_eq!(pull_request.commit, "commit-1");
    assert_eq!(
        pull_request.merge_methods,
        [MergeMethod::Squash, MergeMethod::Merge]
    );
    assert_eq!(pull_request.default_merge_method, Some(MergeMethod::Squash));
    let check = &pull_request.checks[0];
    assert_eq!(
        (check.name.as_str(), check.status),
        ("test", CheckStatus::Passed)
    );
    assert!(check.required);
}

#[tokio::test]
async fn the_work_of_strangers_is_never_ready() {
    for (copy, is_ready_to_merge) in [
        ((true, Some("ADMIN")), true),
        // The user opened it, but its owner decides what is in it.
        ((true, Some("READ")), false),
        ((false, Some("READ")), false),
        ((false, Some("WRITE")), false),
        ((true, None), false),
    ] {
        let github = StandIn::start();
        github.change(1, |it| it.copy = Some(copy));
        let pull = look(&mut Follower::new(github.gh.clone()), LATER).await;
        assert_eq!(is_ready(&pull), is_ready_to_merge, "{copy:?}");
        let outsider = (!is_ready_to_merge).then_some("stranger");
        assert_eq!(pull.outsider.as_deref(), outsider, "{copy:?}");
        let method = MergeMethod::Squash;
        let merged = merge(&github.gh, &address(1), &[], "commit-1", method).await;
        assert_eq!(merged == Ok(Merge::Merged), is_ready_to_merge, "{copy:?}");
        let merges = usize::from(is_ready_to_merge);
        assert_eq!(github.state().merges.len(), merges, "{copy:?}");
    }
}

#[tokio::test]
async fn says_what_is_in_the_way() {
    use MergeBlocker::*;
    assert_eq!(blockers(|it| it.is_draft = true).await, [Draft]);
    assert_eq!(
        blockers(|it| it.merge_state = "BEHIND").await,
        [BehindTarget]
    );
    assert_eq!(blockers(|it| it.merge_state = "BLOCKED").await, [OtherRule]);
    assert_eq!(blockers(|it| it.merge_state = "UNKNOWN").await, [Unknown]);
    let conflicts = |it: &mut Pull| (it.mergeable, it.merge_state) = ("CONFLICTING", "DIRTY");
    assert_eq!(blockers(conflicts).await, [Conflicts]);
    let several = |it: &mut Pull| {
        it.merge_state = "BLOCKED";
        it.checks.push(CheckRun::done("lint", "FAILURE"));
        it.checks.push(CheckRun::running("build"));
    };
    assert_eq!(blockers(several).await, [ChecksRunning, ChecksFailed]);
}

#[tokio::test]
async fn understands_every_result_of_a_check() {
    use MergeBlocker::*;
    for fine in ["SUCCESS", "NEUTRAL", "SKIPPED"] {
        let result = blockers(|it| it.checks = vec![CheckRun::done("test", fine)]).await;
        assert_eq!(result, [], "{fine}");
    }
    for bad in ["FAILURE", "TIMED_OUT", "CANCELLED", "STARTUP_FAILURE"] {
        let result = blockers(|it| it.checks = vec![CheckRun::done("test", bad)]).await;
        assert_eq!(result, [ChecksFailed], "{bad}");
    }
    let old_style = |state| move |it: &mut Pull| it.statuses = vec![("ci", state)];
    assert_eq!(blockers(old_style("SUCCESS")).await, []);
    assert_eq!(blockers(old_style("PENDING")).await, [ChecksRunning]);
    assert_eq!(blockers(old_style("ERROR")).await, [ChecksFailed]);
    // A repository without any checks.
    assert_eq!(blockers(|it| it.checks.clear()).await, []);
}

#[tokio::test]
async fn understands_reviews() {
    use MergeBlocker::*;
    let decided = |decision| move |it: &mut Pull| it.review_decision = Some(decision);
    assert_eq!(blockers(decided("APPROVED")).await, []);
    assert_eq!(blockers(decided("REVIEW_REQUIRED")).await, [ReviewNeeded]);
    assert_eq!(
        blockers(decided("CHANGES_REQUESTED")).await,
        [ChangesRequested]
    );
    // Without a rule about reviews GitHub decides nothing.
    let asked = |it: &mut Pull| it.requested_reviews = 1;
    assert_eq!(blockers(asked).await, [ReviewNeeded]);
    let unhappy = |it: &mut Pull| it.reviews = vec!["APPROVED", "CHANGES_REQUESTED"];
    assert_eq!(blockers(unhappy).await, [ChangesRequested]);
    let one_of_two = |it: &mut Pull| (it.requested_reviews, it.reviews) = (1, vec!["APPROVED"]);
    assert_eq!(blockers(one_of_two).await, []);
}

#[tokio::test]
async fn only_the_latest_run_of_a_check_counts() {
    let again = |status, conclusion, started_at| CheckRun {
        status,
        conclusion,
        started_at,
        completed_at: None,
        ..CheckRun::done("test", "")
    };
    let old = CheckRun::done("test", "FAILURE");
    let passed = again("COMPLETED", Some("SUCCESS"), Some("2026-12-30T10:05:00Z"));
    for checks in [vec![old.clone(), passed.clone()], vec![passed, old.clone()]] {
        assert_eq!(blockers(|it| it.checks = checks).await, []);
    }
    let queued = again("QUEUED", None, None);
    for checks in [vec![old.clone(), queued.clone()], vec![queued, old]] {
        let result = blockers(|it| it.checks = checks).await;
        assert_eq!(result, [MergeBlocker::ChecksRunning]);
    }
}

#[tokio::test]
async fn a_run_that_never_started_can_be_the_older_one() {
    let cancelled = CheckRun {
        started_at: None,
        completed_at: Some("2026-12-30T09:59:00Z"),
        ..CheckRun::done("test", "CANCELLED")
    };
    let passed = CheckRun::done("test", "SUCCESS");
    for checks in [
        vec![cancelled.clone(), passed.clone()],
        vec![passed, cancelled],
    ] {
        assert_eq!(blockers(|it| it.checks = checks).await, []);
    }
}

#[tokio::test]
async fn checks_with_the_same_name_stay_apart() {
    let from = |app, conclusion| CheckRun {
        app,
        ..CheckRun::done("test", conclusion)
    };
    let two_apps = vec![from("one", "FAILURE"), from("two", "SUCCESS")];
    assert_eq!(
        blockers(|it| it.checks = two_apps).await,
        [MergeBlocker::ChecksFailed]
    );
    let other_workflow = CheckRun {
        workflow: "W_2",
        ..CheckRun::done("test", "SUCCESS")
    };
    let two_workflows = vec![CheckRun::done("test", "FAILURE"), other_workflow];
    assert_eq!(
        blockers(|it| it.checks = two_workflows).await,
        [MergeBlocker::ChecksFailed]
    );
    let with_status = |it: &mut Pull| {
        it.checks = vec![from("one", "FAILURE")];
        it.statuses = vec![("test", "SUCCESS")];
    };
    assert_eq!(blockers(with_status).await, [MergeBlocker::ChecksFailed]);
}

#[tokio::test]
async fn waits_for_jobs_that_have_not_started() {
    let github = StandIn::start();
    github.change(1, |it| it.checks[0].suite_status = "IN_PROGRESS");
    let mut follower = Follower::new(github.gh.clone());
    for minute in 0..4 {
        let pull_request = look(&mut follower, LATER + minute * MINUTE).await;
        assert_eq!(pull_request.blockers, [MergeBlocker::ChecksRunning]);
    }
    // The free requests do not show this.
    github.change(1, |it| it.checks[0].suite_status = "COMPLETED");
    let pull_request = look(&mut follower, LATER + 4 * MINUTE).await;
    assert!(is_ready(&pull_request));
}

#[tokio::test]
async fn costs_nothing_when_nothing_changes() {
    let github = StandIn::start();
    github.change(1, |it| it.checks = vec![CheckRun::running("test")]);
    let mut follower = Follower::new(github.gh.clone());
    // The second round reads again, in case GitHub's first answer was a little old.
    look(&mut follower, LATER).await;
    look(&mut follower, LATER + MINUTE).await;
    github.take_requests();
    for minute in 2..6 {
        look(&mut follower, LATER + minute * MINUTE).await;
    }
    let (requests, counted) = github.take_requests();
    assert_eq!((requests.len(), counted), (12, 0));

    github.change(1, |it| it.checks = vec![CheckRun::done("test", "SUCCESS")]);
    let pull_request = look(&mut follower, LATER + 6 * MINUTE).await;
    assert!(is_ready(&pull_request));
}

#[tokio::test]
async fn reads_everything_now_and_then() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let mut follower = Follower::new(github.gh.clone());
    look(&mut follower, LATER).await;
    look(&mut follower, LATER + MINUTE).await;
    github.change(1, |it| it.merge_state = "BLOCKED");
    let soon = look(&mut follower, LATER + 2 * MINUTE).await;
    assert_eq!(soon.blockers, []);
    let later = look(&mut follower, LATER + 11 * MINUTE).await;
    assert_eq!(later.blockers, [MergeBlocker::OtherRule]);
}

#[tokio::test]
async fn says_whose_comments_come_from_people_who_can_push() {
    let github = StandIn::start();
    let people = [Some("writer"), Some("reader"), Some("robot"), None];
    let thread = |author| Thread {
        author,
        text: "This leaks",
        is_resolved: false,
    };
    github.change(1, |it| it.threads = people.map(thread).into());
    let mut follower = Follower::new(github.gh.clone());
    let seen = look(&mut follower, LATER).await;
    let can_push = seen.open_comments.iter().map(|it| it.author_can_push);
    assert_eq!(can_push.collect::<Vec<_>>(), [true, false, false, false]);

    // It is remembered, but not for long.
    let asked = |github: &StandIn| {
        let state = github.state();
        let requests = state.requests.iter();
        requests.filter(|it| it.ends_with("/permission")).count()
    };
    look(&mut follower, LATER + MINUTE).await;
    assert_eq!(asked(&github), 2);
    look(&mut follower, LATER + 12 * MINUTE).await;
    assert_eq!(asked(&github), 4);

    // GitHub does not tell everyone.
    let refused = Failure {
        status: 403,
        headers: "",
        message: "Must have push access",
    };
    github.state().failures = vec![("/permission", refused)];
    let seen = look(&mut follower, LATER + 24 * MINUTE).await;
    assert!(!seen.open_comments[0].author_can_push);
}

#[tokio::test]
async fn follows_comments_until_they_are_resolved() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let mut follower = Follower::new(github.gh.clone());
    look(&mut follower, LATER).await;
    look(&mut follower, LATER + MINUTE).await;

    github.change(1, |it| {
        it.threads = vec![
            Thread {
                author: None,
                text: "Fixed already",
                is_resolved: true,
            },
            Thread {
                author: None,
                text: "This leaks",
                is_resolved: false,
            },
        ];
    });
    let commented = look(&mut follower, LATER + 2 * MINUTE).await;
    assert_eq!(commented.blockers, [MergeBlocker::OpenComments]);
    let comment = &commented.open_comments[0];
    assert_eq!(comment.text, "This leaks");
    assert_eq!(comment.author, "ghost");
    assert_eq!(
        (comment.path.as_deref(), comment.line),
        (Some("src/main.rs"), Some(7))
    );

    look(&mut follower, LATER + 3 * MINUTE).await;
    look(&mut follower, LATER + 4 * MINUTE).await;
    // The free requests do not show this.
    github.change(1, |it| it.threads[1].is_resolved = true);
    let resolved = look(&mut follower, LATER + 5 * MINUTE).await;
    assert!(is_ready(&resolved));
}

#[tokio::test]
async fn gives_checks_time_to_start_after_a_push() {
    let github = StandIn::start();
    github.change(1, |it| it.checks.clear());
    let mut follower = Follower::new(github.gh.clone());
    let opened = look(&mut follower, OPENED + MINUTE).await;
    assert_eq!(opened.blockers, [MergeBlocker::ChecksNotStarted]);
    let without_checks = look(&mut follower, OPENED + 2 * MINUTE).await;
    assert!(is_ready(&without_checks));

    github.change(1, |it| it.commit = "commit-2".into());
    let pushed = look(&mut follower, LATER).await;
    assert_eq!(pushed.commit, "commit-2");
    assert_eq!(pushed.blockers, [MergeBlocker::ChecksNotStarted]);
    github.change(1, |it| it.checks = vec![CheckRun::running("test")]);
    let running = look(&mut follower, LATER + MINUTE).await;
    assert_eq!(running.blockers, [MergeBlocker::ChecksRunning]);
}

#[tokio::test]
async fn knows_a_new_push_after_a_restart() {
    let github = StandIn::start();
    github.change(1, |it| {
        it.checks.clear();
        it.updated_at = "2026-12-30T11:00:00Z";
    });
    let mut follower = Follower::new(github.gh.clone());
    let pushed = look(&mut follower, LATER + MINUTE).await;
    assert_eq!(pushed.blockers, [MergeBlocker::ChecksNotStarted]);
    let without_checks = look(&mut follower, LATER + 2 * MINUTE).await;
    assert!(is_ready(&without_checks));
}

#[tokio::test]
async fn notices_a_push_while_it_reads() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.state().late_push = Some("commit-2");
    let mut follower = Follower::new(github.gh.clone());
    let followed = [Followed::PullRequest(address(1))];
    for minute in 0..2 {
        let now = LATER + minute * MINUTE;
        let round = follower.round(&followed, now).await;
        let seen = &round.pull_requests[0];
        assert_eq!(seen.commit_since, now);
        let pushed = seen.details.as_ref().unwrap();
        assert_eq!(pushed.commit, "commit-2");
        assert_eq!(pushed.blockers, [MergeBlocker::ChecksNotStarted]);
    }
}

#[tokio::test]
async fn reads_long_lists_to_the_end() {
    let github = StandIn::start();
    github.change(1, |it| {
        it.checks = (0..230)
            .map(|number| CheckRun::done(&format!("test {number}"), "SUCCESS"))
            .collect();
        it.threads = vec![
            Thread {
                author: None,
                text: "Fine",
                is_resolved: true,
            };
            110
        ];
        it.threads[105].is_resolved = false;
    });
    let mut follower = Follower::new(github.gh.clone());
    let pull_request = look(&mut follower, LATER).await;
    assert_eq!(pull_request.checks.len(), 230);
    assert_eq!(pull_request.open_comments.len(), 1);

    github.change(1, |it| it.threads.clear());
    look(&mut follower, LATER + MINUTE).await;
    look(&mut follower, LATER + 2 * MINUTE).await;
    // Beyond the page that the free request covers.
    github.change(1, |it| it.checks[220].conclusion = Some("FAILURE"));
    let failed = look(&mut follower, LATER + 3 * MINUTE).await;
    assert_eq!(failed.blockers, [MergeBlocker::ChecksFailed]);
}

#[tokio::test]
async fn finds_the_pull_requests_of_a_branch() {
    let github = StandIn::start();
    let branch = |name: &str| Followed::Branch {
        repository: repository(),
        name: name.into(),
        since: OPENED,
    };
    let followed = [branch("fix/#12"), branch("topic")];
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&followed, LATER).await;
    assert_eq!(round.problem, None);
    assert!(round.pull_requests.is_empty());

    for number in [1, 2] {
        github.change(number, |it| it.branch = "fix/#12".into());
    }
    github.change(1, |it| it.created_at = "2026-12-29T10:00:00Z");
    github.change(3, |it| it.owner = "someone".into());
    github.change(4, |_| {});
    let round = follower.round(&followed, LATER + MINUTE).await;
    assert_eq!(
        round.found[0].addresses,
        [address(2)],
        "not the one from an older branch"
    );
    assert_eq!(
        round.found[1].addresses,
        [address(4)],
        "not the one from a fork"
    );
    assert!(round.pull_requests.iter().all(|it| it.details.is_some()));

    let round = follower.round(&followed[1..], LATER + 2 * MINUTE).await;
    let ids: Vec<_> = round
        .pull_requests
        .into_iter()
        .map(|it| it.address)
        .collect();
    assert_eq!(ids, [address(4)]);
}

#[tokio::test]
async fn stops_asking_about_merged_ones() {
    let github = StandIn::start();
    github.change(1, |it| it.state = "CLOSED");
    let mut follower = Follower::new(github.gh.clone());
    let closed = look(&mut follower, LATER).await;
    assert_eq!(closed.state, PullRequestState::Closed);
    assert!(!is_ready(&closed));
    look(&mut follower, LATER + MINUTE).await;

    // Closed ones can be opened again.
    github.change(1, |it| it.state = "OPEN");
    let opened = look(&mut follower, LATER + 2 * MINUTE).await;
    assert!(is_ready(&opened));

    github.change(1, |it| it.state = "MERGED");
    let merged = look(&mut follower, LATER + 3 * MINUTE).await;
    assert_eq!(merged.state, PullRequestState::Merged);
    look(&mut follower, LATER + 4 * MINUTE).await;
    github.take_requests();
    look(&mut follower, LATER + 30 * MINUTE).await;
    assert_eq!(github.take_requests().0.len(), 0);
}

#[tokio::test]
async fn says_why_github_cannot_be_used() {
    let nowhere = Gh {
        program: Some(PathBuf::from("/nowhere/gh")),
        ..Gh::default()
    };
    let round = Follower::new(nowhere).round(&first(), LATER).await;
    assert_eq!(round.problem, Some(Problem::Missing));

    let empty = tempfile::tempdir().unwrap();
    let mut follower = Follower::new(gh_with(empty.path()));
    let round = follower.round(&first(), LATER).await;
    // There can be another login for another GitHub.
    assert_eq!(round.problem, None);
    assert_eq!(round.pull_requests[0].problem, Some(Problem::NotSignedIn));

    let github = StandIn::start();
    let expired = Failure {
        status: 401,
        headers: "",
        message: "Bad credentials",
    };
    github.state().failures = vec![("/", expired)];
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&first(), LATER).await;
    assert_eq!(
        round.pull_requests[0].problem,
        Some(Problem::SignInRejected)
    );
}

#[tokio::test]
async fn one_that_cannot_be_read_does_not_stop_the_others() {
    let github = StandIn::start();
    github.change(2, |_| {});
    github.change(3, |_| {});
    let refused = Failure {
        status: 403,
        headers: "",
        message: "Resource protected by organization SAML enforcement",
    };
    let broken = Failure {
        status: 502,
        headers: "",
        message: "",
    };
    github.state().failures = vec![("pulls/2", refused)];
    let followed: Vec<_> = (1..=3)
        .map(|it| Followed::PullRequest(address(it)))
        .collect();
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&followed, LATER).await;
    assert_eq!(round.problem, None);
    assert_eq!(round.pull_requests[0].problem, Some(Problem::NotFound));
    let problem = round.pull_requests[1].problem.clone().unwrap();
    assert!(problem.to_string().contains("SAML"));
    assert!(round.pull_requests[2].details.is_some());

    // GitHub failing for one does not keep the next one from being read.
    github.state().failures = vec![("pulls/2", broken)];
    github.change(3, |it| it.is_draft = true);
    let round = follower.round(&followed, LATER + MINUTE).await;
    assert!(matches!(round.problem, Some(Problem::Unreachable(_))));
    let third = round.pull_requests[2].details.clone().unwrap();
    assert!(third.draft);
}

#[tokio::test]
async fn keeps_what_it_knew_while_github_is_away() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let mut follower = Follower::new(github.gh.clone());
    let before = look(&mut follower, LATER).await;
    look(&mut follower, LATER + MINUTE).await;

    // The free requests work and show a change, but reading it fails.
    let broken = Failure {
        status: 502,
        headers: "",
        message: "",
    };
    github.state().failures = vec![("graphql", broken)];
    github.change(1, |it| it.is_draft = true);
    let round = follower.round(&first(), LATER + 2 * MINUTE).await;
    assert!(matches!(round.problem, Some(Problem::Unreachable(_))));
    assert_eq!(round.pull_requests[0].details, Some(before));

    github.state().failures.clear();
    let after = look(&mut follower, LATER + 3 * MINUTE).await;
    assert!(after.draft);
}

#[tokio::test]
async fn waits_when_github_has_had_enough() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.change(2, |_| {});
    let followed = [1, 2].map(|it| Followed::PullRequest(address(it)));
    let limit = Failure {
        status: 403,
        headers: "Retry-After: 1\r\n",
        message: "You have exceeded a secondary rate limit",
    };
    github.state().failures = vec![("pulls/2", limit)];
    let mut follower = Follower::new(github.gh.clone());
    // The follower's clock has to agree with the real one here.
    let now = skipper_server::store::now();
    let until = |round: skipper_server::github::Round| match round.problem {
        Some(Problem::Limited { until }) => until,
        other => panic!("{other:?}"),
    };
    let first_wait = until(follower.round(&followed, now).await);
    assert!(first_wait >= now + MINUTE);
    github.take_requests();
    until(follower.round(&followed, now + MINUTE / 2).await);
    assert_eq!(github.take_requests().0.len(), 0, "it asks for nothing");

    let again = first_wait + 1;
    let second_wait = until(follower.round(&followed, again).await);
    assert!(
        second_wait >= again + 2 * MINUTE,
        "it waits longer each time"
    );

    github.state().failures.clear();
    let round = follower.round(&followed, second_wait).await;
    assert_eq!(round.problem, None);
    assert!(round.pull_requests[1].details.is_some());
}

/// Merges what a follower just saw, as the user would.
async fn merge_seen(github: &StandIn, number: u32) -> Result<Merge, Problem> {
    let followed = [Followed::PullRequest(address(number))];
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&followed, LATER).await;
    let known = round.pull_requests[0].details.clone().unwrap();
    let method = MergeMethod::Squash;
    let address = address(number);
    merge(&github.gh, &address, &known.blockers, &known.commit, method).await
}

#[tokio::test]
async fn merges_what_the_user_saw() {
    let github = StandIn::start();
    github.change(1, |_| {});
    assert_eq!(merge_seen(&github, 1).await, Ok(Merge::Merged));
    let asked = json!({ "sha": "commit-1", "merge_method": "squash" });
    assert_eq!(github.state().merges, [asked]);

    // Once more, as when the first answer never reached the app.
    assert_eq!(merge_seen(&github, 1).await, Ok(Merge::Merged));
    assert_eq!(github.state().merges.len(), 1);
}

#[tokio::test]
async fn does_not_merge_anything_else() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.change(2, |it| it.is_draft = true);
    github.change(3, |it| it.state = "CLOSED");
    let draft = Merge::NotReady(vec![MergeBlocker::Draft]);
    assert_eq!(merge_seen(&github, 2).await, Ok(draft));
    assert_eq!(merge_seen(&github, 3).await, Ok(Merge::Closed));

    let mut follower = Follower::new(github.gh.clone());
    let known = look(&mut follower, LATER).await;
    let try_merge = async || {
        let known = &known.blockers;
        merge(
            &github.gh,
            &address(1),
            known,
            "commit-1",
            MergeMethod::Merge,
        )
        .await
    };
    // Pushed after the user looked.
    github.change(1, |it| it.commit = "commit-2".into());
    assert_eq!(try_merge().await, Ok(Merge::Outdated));
    github.state().pulls.clear();
    assert_eq!(try_merge().await, Err(Problem::NotFound));
    assert!(github.state().merges.is_empty());
}

#[tokio::test]
async fn does_not_merge_when_the_user_changed_their_mind() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let method = MergeMethod::Squash;
    for (is_wanted, expected) in [(false, Merge::Unwanted), (true, Merge::Merged)] {
        let asked = || is_wanted;
        let result = merge_if(&github.gh, &address(1), &[], "commit-1", method, asked).await;
        assert_eq!(result, Ok(expected));
        assert_eq!(github.state().merges.len(), usize::from(is_wanted));
    }
}

#[tokio::test]
async fn does_not_merge_before_checks_could_start() {
    let github = StandIn::start();
    github.change(1, |it| it.checks.clear());
    let mut follower = Follower::new(github.gh.clone());
    let known = look(&mut follower, OPENED + MINUTE / 2).await;
    let result = merge(
        &github.gh,
        &address(1),
        &known.blockers,
        "commit-1",
        MergeMethod::Merge,
    )
    .await;
    let not_started = Merge::NotReady(vec![MergeBlocker::ChecksNotStarted]);
    assert_eq!(result, Ok(not_started));
    assert!(github.state().merges.is_empty());
}

#[tokio::test]
async fn knows_it_merged_when_the_answer_is_lost() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.state().loses_merge_answer = true;
    assert_eq!(merge_seen(&github, 1).await, Ok(Merge::Merged));
}

#[tokio::test]
async fn passes_on_why_github_refused_to_merge() {
    let github = StandIn::start();
    github.change(1, |_| {});
    let queue = Failure {
        status: 405,
        headers: "",
        message: "Changes must be made through the merge queue",
    };
    github.state().failures = vec![("PUT", queue.clone())];
    let refused = Problem::Refused(queue.message.into());
    assert_eq!(merge_seen(&github, 1).await, Err(refused));
}

#[tokio::test]
async fn contacts_only_hosts_the_user_has_signed_in_to() {
    let github = StandIn::start();
    let mut gh = github.gh.clone();
    // `gh` would send this to any address that is not GitHub itself.
    let token = gh.environment.iter_mut();
    for (_, value) in token.filter(|(name, _)| name == "GH_ENTERPRISE_TOKEN") {
        *value = "not-a-real-token-of-someone".into();
    }
    let mut address = address(1);
    address.repository.host = "github.example.com".into();
    let mut follower = Follower::new(gh.clone());
    let round = follower
        .round(&[Followed::PullRequest(address)], LATER)
        .await;
    assert_eq!(round.pull_requests[0].problem, Some(Problem::NotSignedIn));
    assert!(gh.account("github.example.com").await.is_err());
    assert_eq!(github.take_requests().0, Vec::<String>::new());

    // Unless the user named it as theirs.
    gh.environment
        .push(("GH_HOST".into(), "github.example.com".into()));
    let _ = gh.account("github.example.com").await;
    assert_eq!(github.take_requests().0.len(), 1);
}

#[tokio::test]
async fn knows_whether_github_protects_the_main_branch() {
    use MainBranchRule::*;
    let old = |is_admin_enforced: bool, exceptions: u32| {
        json!({
            "requiresApprovingReviews": true,
            "requiredApprovingReviewCount": 1,
            "isAdminEnforced": is_admin_enforced,
            "bypassPullRequestAllowances": { "totalCount": exceptions },
        })
    };
    let none = json!(null);
    let seen = |count: u32| json!({ "requiredApprovingReviewCount": count });
    let new = |count: u32| {
        json!([
            { "type": "deletion", "ruleset_id": 5 },
            {
                "type": "pull_request",
                "ruleset_id": 5,
                "parameters": { "required_approving_review_count": count },
            },
        ])
    };
    let no_rules = json!([]);
    let never = Some("never");
    for (permission, old_rule, visible, rules, bypass, expected) in [
        ("ADMIN", &none, &none, &no_rules, never, Unprotected),
        (
            "ADMIN",
            &old(true, 0),
            &none,
            &no_rules,
            never,
            NeedsApproval,
        ),
        (
            "ADMIN",
            &old(false, 0),
            &none,
            &no_rules,
            never,
            CanBeBypassed,
        ),
        (
            "WRITE",
            &old(false, 0),
            &none,
            &no_rules,
            never,
            NeedsApproval,
        ),
        (
            "WRITE",
            &old(true, 1),
            &none,
            &no_rules,
            never,
            CanBeBypassed,
        ),
        // The account sees that there is a rule, and not who may pass it.
        ("WRITE", &none, &seen(1), &no_rules, never, Unknown),
        ("WRITE", &none, &seen(0), &no_rules, never, Unprotected),
        ("ADMIN", &none, &none, &new(1), never, NeedsApproval),
        (
            "ADMIN",
            &none,
            &none,
            &new(1),
            Some("always"),
            CanBeBypassed,
        ),
        ("ADMIN", &none, &none, &new(1), None, Unknown),
        ("ADMIN", &none, &none, &new(0), never, Unprotected),
        (
            "ADMIN",
            &old(false, 0),
            &none,
            &new(1),
            never,
            NeedsApproval,
        ),
    ] {
        let github = StandIn::start();
        github.state().main_branch = json!({
            "viewerPermission": permission,
            "defaultBranchRef": {
                "name": "release/next",
                "branchProtectionRule": old_rule,
                "refUpdateRule": visible,
            },
        });
        github.state().rules = rules.clone();
        github.state().bypass = bypass;
        let rule = main_branch_rule(&github.gh, &repository()).await;
        let case = format!("{permission} {old_rule} {visible} {rules} {bypass:?}");
        assert_eq!(rule, Ok(expected), "{case}");
    }

    let github = StandIn::start();
    github.state().main_branch = json!({
        "viewerPermission": "ADMIN",
        "defaultBranchRef": { "name": "release/next" },
    });
    let refuse = |message| {
        let refused = Failure {
            status: 403,
            headers: "",
            message,
        };
        github.state().failures = vec![("/rules/", refused)];
    };
    refuse("Upgrade to GitHub Pro or make this repository public to enable this feature.");
    let rule = main_branch_rule(&github.gh, &repository()).await;
    assert_eq!(rule, Ok(Unprotected));
    refuse("Resource not accessible");
    let rule = main_branch_rule(&github.gh, &repository()).await;
    assert_eq!(rule, Ok(Unknown));
}
