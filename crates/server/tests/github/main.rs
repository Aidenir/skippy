//! Follows and merges pull requests with the real `gh`, against a stand-in for GitHub.

mod stand_in;

use std::path::PathBuf;

use serde_json::json;
use skipper_server::github::{
    Blocker, CheckState, Followed, Follower, Gh, Merge, MergeMethod, Problem, PullRequest, State,
    merge,
};
use stand_in::{CheckRun, Failure, Pull, StandIn, Thread, gh_with, id, repository};

const MINUTE: u64 = 60 * 1000;
/// 2026-12-30T10:00:00Z, when the stand-in's pull requests are opened.
const OPENED: u64 = 1_798_624_800_000;
/// Long enough after that for checks to have started.
const LATER: u64 = OPENED + 60 * MINUTE;

fn first() -> [Followed; 1] {
    [Followed::PullRequest(id(1))]
}

async fn look(follower: &mut Follower, now: u64) -> PullRequest {
    let round = follower.round(&first(), now).await;
    assert_eq!(round.problem, None);
    let seen = &round.pull_requests[0];
    assert_eq!(seen.problem, None);
    seen.pull_request.clone().unwrap()
}

/// What a new follower says about a pull request like this.
async fn blockers(change: impl FnOnce(&mut Pull)) -> Vec<Blocker> {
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
    assert!(pull_request.is_ready_to_merge());
    assert_eq!(pull_request.title, "Add a thing");
    assert_eq!(pull_request.branch, "topic");
    assert_eq!(pull_request.target_branch, "main");
    assert_eq!(pull_request.commit, "commit-1");
    assert_eq!(
        pull_request.merge_methods,
        [MergeMethod::Squash, MergeMethod::Merge]
    );
    let check = &pull_request.checks[0];
    assert_eq!(
        (check.name.as_str(), check.state),
        ("test", CheckState::Passed)
    );
    assert!(check.is_required);
}

#[tokio::test]
async fn says_what_is_in_the_way() {
    use Blocker::*;
    assert_eq!(blockers(|it| it.is_draft = true).await, [Draft]);
    assert_eq!(blockers(|it| it.merge_state = "BEHIND").await, [Behind]);
    assert_eq!(blockers(|it| it.merge_state = "BLOCKED").await, [OtherRule]);
    assert_eq!(blockers(|it| it.merge_state = "UNKNOWN").await, [Undecided]);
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
    use Blocker::*;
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
    use Blocker::*;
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
        assert_eq!(result, [Blocker::ChecksRunning]);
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
        [Blocker::ChecksFailed]
    );
    let other_workflow = CheckRun {
        workflow: "W_2",
        ..CheckRun::done("test", "SUCCESS")
    };
    let two_workflows = vec![CheckRun::done("test", "FAILURE"), other_workflow];
    assert_eq!(
        blockers(|it| it.checks = two_workflows).await,
        [Blocker::ChecksFailed]
    );
    let with_status = |it: &mut Pull| {
        it.checks = vec![from("one", "FAILURE")];
        it.statuses = vec![("test", "SUCCESS")];
    };
    assert_eq!(blockers(with_status).await, [Blocker::ChecksFailed]);
}

#[tokio::test]
async fn waits_for_jobs_that_have_not_started() {
    let github = StandIn::start();
    github.change(1, |it| it.checks[0].suite_status = "IN_PROGRESS");
    let mut follower = Follower::new(github.gh.clone());
    for minute in 0..4 {
        let pull_request = look(&mut follower, LATER + minute * MINUTE).await;
        assert_eq!(pull_request.blockers, [Blocker::ChecksRunning]);
    }
    // The free requests do not show this.
    github.change(1, |it| it.checks[0].suite_status = "COMPLETED");
    let pull_request = look(&mut follower, LATER + 4 * MINUTE).await;
    assert!(pull_request.is_ready_to_merge());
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
    assert!(pull_request.is_ready_to_merge());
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
    assert_eq!(later.blockers, [Blocker::OtherRule]);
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
                text: "Fixed already",
                is_resolved: true,
            },
            Thread {
                text: "This leaks",
                is_resolved: false,
            },
        ];
    });
    let commented = look(&mut follower, LATER + 2 * MINUTE).await;
    assert_eq!(commented.blockers, [Blocker::OpenComments]);
    let comment = &commented.open_comments[0];
    assert_eq!(comment.text, "This leaks");
    assert_eq!(comment.author, "ghost");
    assert_eq!(
        (comment.file.as_str(), comment.line),
        ("src/main.rs", Some(7))
    );

    look(&mut follower, LATER + 3 * MINUTE).await;
    look(&mut follower, LATER + 4 * MINUTE).await;
    // The free requests do not show this.
    github.change(1, |it| it.threads[1].is_resolved = true);
    let resolved = look(&mut follower, LATER + 5 * MINUTE).await;
    assert!(resolved.is_ready_to_merge());
}

#[tokio::test]
async fn gives_checks_time_to_start_after_a_push() {
    let github = StandIn::start();
    github.change(1, |it| it.checks.clear());
    let mut follower = Follower::new(github.gh.clone());
    let opened = look(&mut follower, OPENED + MINUTE).await;
    assert_eq!(opened.blockers, [Blocker::ChecksNotStarted]);
    let without_checks = look(&mut follower, OPENED + 2 * MINUTE).await;
    assert!(without_checks.is_ready_to_merge());

    github.change(1, |it| it.commit = "commit-2".into());
    let pushed = look(&mut follower, LATER).await;
    assert_eq!(pushed.commit, "commit-2");
    assert_eq!(pushed.blockers, [Blocker::ChecksNotStarted]);
    github.change(1, |it| it.checks = vec![CheckRun::running("test")]);
    let running = look(&mut follower, LATER + MINUTE).await;
    assert_eq!(running.blockers, [Blocker::ChecksRunning]);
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
    assert_eq!(pushed.blockers, [Blocker::ChecksNotStarted]);
    let without_checks = look(&mut follower, LATER + 2 * MINUTE).await;
    assert!(without_checks.is_ready_to_merge());
}

#[tokio::test]
async fn notices_a_push_while_it_reads() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.state().late_push = Some("commit-2");
    let mut follower = Follower::new(github.gh.clone());
    for minute in 0..2 {
        let pushed = look(&mut follower, LATER + minute * MINUTE).await;
        assert_eq!(pushed.commit, "commit-2");
        assert_eq!(pushed.blockers, [Blocker::ChecksNotStarted]);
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
    assert_eq!(failed.blockers, [Blocker::ChecksFailed]);
}

#[tokio::test]
async fn finds_the_pull_requests_of_a_branch() {
    let github = StandIn::start();
    let branch = |owner: &str, name: &str| Followed::Branch {
        repository: repository(),
        owner: owner.into(),
        name: name.into(),
        since: OPENED,
    };
    let followed = [branch("acme", "fix/#12"), branch("someone", "topic")];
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
        round.found[0].ids,
        [id(2)],
        "not the one from an older branch"
    );
    assert_eq!(
        round.found[1].ids,
        [id(3)],
        "not the one with the same name"
    );
    assert!(
        round
            .pull_requests
            .iter()
            .all(|it| it.pull_request.is_some())
    );

    let round = follower.round(&followed[1..], LATER + 2 * MINUTE).await;
    let ids: Vec<_> = round.pull_requests.into_iter().map(|it| it.id).collect();
    assert_eq!(ids, [id(3)]);
}

#[tokio::test]
async fn stops_asking_about_merged_ones() {
    let github = StandIn::start();
    github.change(1, |it| it.state = "CLOSED");
    let mut follower = Follower::new(github.gh.clone());
    let closed = look(&mut follower, LATER).await;
    assert_eq!(closed.state, State::Closed);
    assert!(!closed.is_ready_to_merge());
    look(&mut follower, LATER + MINUTE).await;

    // Closed ones can be opened again.
    github.change(1, |it| it.state = "OPEN");
    let opened = look(&mut follower, LATER + 2 * MINUTE).await;
    assert!(opened.is_ready_to_merge());

    github.change(1, |it| it.state = "MERGED");
    let merged = look(&mut follower, LATER + 3 * MINUTE).await;
    assert_eq!(merged.state, State::Merged);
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
    assert_eq!(round.problem, Some(Problem::NotSignedIn));

    let github = StandIn::start();
    let expired = Failure {
        status: 401,
        headers: "",
        message: "Bad credentials",
    };
    github.state().failures = vec![("/", expired)];
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&first(), LATER).await;
    assert_eq!(round.problem, Some(Problem::NotSignedIn));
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
    let followed: Vec<_> = (1..=3).map(|it| Followed::PullRequest(id(it))).collect();
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&followed, LATER).await;
    assert_eq!(round.problem, None);
    assert_eq!(round.pull_requests[0].problem, Some(Problem::NotFound));
    let problem = round.pull_requests[1].problem.clone().unwrap();
    assert!(problem.to_string().contains("SAML"));
    assert!(round.pull_requests[2].pull_request.is_some());

    // GitHub failing for one does not keep the next one from being read.
    github.state().failures = vec![("pulls/2", broken)];
    github.change(3, |it| it.is_draft = true);
    let round = follower.round(&followed, LATER + MINUTE).await;
    assert!(matches!(round.problem, Some(Problem::Unreachable(_))));
    let third = round.pull_requests[2].pull_request.clone().unwrap();
    assert!(third.is_draft);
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
    assert_eq!(round.pull_requests[0].pull_request, Some(before));

    github.state().failures.clear();
    let after = look(&mut follower, LATER + 3 * MINUTE).await;
    assert!(after.is_draft);
}

#[tokio::test]
async fn waits_when_github_has_had_enough() {
    let github = StandIn::start();
    github.change(1, |_| {});
    github.change(2, |_| {});
    let followed = [1, 2].map(|it| Followed::PullRequest(id(it)));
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
    assert!(round.pull_requests[1].pull_request.is_some());
}

/// Merges what a follower just saw, as the user would.
async fn merge_seen(github: &StandIn, number: u64) -> Result<Merge, Problem> {
    let followed = [Followed::PullRequest(id(number))];
    let mut follower = Follower::new(github.gh.clone());
    let round = follower.round(&followed, LATER).await;
    let known = round.pull_requests[0].pull_request.clone().unwrap();
    merge(&github.gh, &known, &known.commit, MergeMethod::Squash).await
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
    let draft = Merge::NotReady(vec![Blocker::Draft]);
    assert_eq!(merge_seen(&github, 2).await, Ok(draft));
    assert_eq!(merge_seen(&github, 3).await, Ok(Merge::Closed));

    let mut follower = Follower::new(github.gh.clone());
    let known = look(&mut follower, LATER).await;
    let try_merge = async |known: &PullRequest, commit: &str| {
        merge(&github.gh, known, commit, MergeMethod::Merge).await
    };
    // The follower knows a newer commit than the user saw.
    assert_eq!(try_merge(&known, "commit-0").await, Ok(Merge::Outdated));
    // GitHub has a newer commit than the follower knows.
    github.change(1, |it| it.commit = "commit-2".into());
    assert_eq!(try_merge(&known, "commit-1").await, Ok(Merge::Outdated));
    github.state().pulls.clear();
    assert_eq!(try_merge(&known, "commit-1").await, Err(Problem::NotFound));
    assert!(github.state().merges.is_empty());
}

#[tokio::test]
async fn does_not_merge_before_checks_could_start() {
    let github = StandIn::start();
    github.change(1, |it| it.checks.clear());
    let mut follower = Follower::new(github.gh.clone());
    let known = look(&mut follower, OPENED + MINUTE / 2).await;
    let result = merge(&github.gh, &known, "commit-1", MergeMethod::Merge).await;
    let not_started = Merge::NotReady(vec![Blocker::ChecksNotStarted]);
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
