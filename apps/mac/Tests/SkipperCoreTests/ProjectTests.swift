import Foundation
import SkipperProtocol
import Testing

@testable import SkipperCore

private func task(
    _ id: TaskId, under parentId: TaskId? = nil, _ status: TaskStatus = .notStarted,
    progress: String? = nil, createdAt: Timestamp = 0, updatedAt: Timestamp = 0
) -> ProjectTask {
    ProjectTask(
        id: id, projectId: "project", parentId: parentId, title: id, description: "",
        ticketId: nil, status: status, progress: progress, closed: nil, createdAt: createdAt,
        updatedAt: updatedAt)
}

private func project(archived: Bool = false, updatedAt: Timestamp = 0) -> Project {
    Project(
        id: "project", title: "", chatId: "chat", agentId: "claude",
        repositoryIds: ["repository"], startFolder: nil, ticketId: nil, pinned: false, archived: archived,
        automaticFixes: false, createdAt: 0, updatedAt: updatedAt)
}

private func pullRequest(
    _ number: UInt32, _ blockers: [MergeBlocker] = [], state: PullRequestState = .open,
    checks: [CheckStatus] = [], merge: MergeProgress? = nil
) -> PullRequest {
    PullRequest(
        id: "\(number)", projectId: "project", taskId: "a",
        repository: GitHubRepository(host: "github.com", name: "example/shop"), number: number,
        url: "https://github.com/example/shop/pull/\(number)",
        details: PullRequestDetails(
            title: "Title", state: state, draft: false, outsider: nil, branch: "a",
            targetBranch: "main",
            commit: "abc",
            checks: checks.map { Check(name: "Tests", status: $0, url: nil, required: true) },
            openComments: [], blockers: blockers, mergeMethods: [.squash],
            defaultMergeMethod: nil), problem: nil, merge: merge, fix: nil, outsideMerge: nil,
        updatedAt: 0)
}

@Test func tasksAreListedWithTheirSubtasks() {
    var overview = Overview()
    for task in [
        task("b", createdAt: 2), task("a", createdAt: 1), task("a2", under: "a", createdAt: 4),
        task("a1", under: "a", createdAt: 3), task("lost", under: "gone", createdAt: 5),
        // Neither of these is reachable, and the app should not hang on them.
        task("x", under: "y"), task("y", under: "x"),
    ] { overview.apply(.task(task)) }
    let rows = overview.taskRows(in: "project")
    #expect(rows.map(\.id) == ["a", "a1", "a2", "b", "lost"])
    #expect(rows.map(\.depth) == [0, 1, 1, 0, 0])
}

@Test func aPullRequestSaysWhatHoldsItUp() {
    #expect(pullRequest(1).summary == "ready to merge")
    #expect(pullRequest(1).isReady)
    let failing = pullRequest(
        2, [.reviewNeeded, .checksFailed], checks: [.passed, .failed, .failed])
    #expect(failing.summary == "2 checks failed")
    #expect(failing.reasonsToWait == ["2 checks failed", "needs a review"])
    #expect(failing.details?.checksSummary == "1 of 3 checks passed")
    #expect(!failing.isReady)
    #expect(pullRequest(3, state: .merged).summary == "merged")
    #expect(pullRequest(4, merge: .requested).summary == "merging")
    #expect(!pullRequest(4, merge: .requested).isReady)
    #expect(pullRequest(5, merge: .failed(MergeFailure(message: "No"))).isReady)
}

@Test func onlyTasksThatCannotGoOnNeedTheUser() {
    var overview = Overview()
    let tasks = [
        task("a", .readyToMerge), task("b", .done), task("c", .working, progress: "writing tests"),
        task("d", .needsYou),
    ]
    for task in tasks { overview.apply(.task(task)) }
    overview.apply(.pullRequest(pullRequest(1)))
    #expect(overview.grouped(tasks).map(\.group) == [.needsYou, .working, .done])
    #expect(overview.grouped(tasks).first?.tasks.map(\.id) == ["a", "d"])
    #expect(overview.activity(of: tasks[0]) == "Ready to merge")
    #expect(overview.activity(of: tasks[2]) == "Writing tests")

    // Once the user has asked for the merge, there is nothing left to do for them.
    overview.apply(.pullRequest(pullRequest(1, merge: .requested)))
    #expect(overview.group(of: tasks[0]) == .waiting)
    #expect(overview.activity(of: tasks[0]) == "Merging")
}

@Test func aTaskInReviewSaysWhatItWaitsFor() {
    var overview = Overview()
    let task = task("a", .inReview)
    #expect(overview.group(of: task) == .waiting)
    overview.apply(.pullRequest(pullRequest(1)))
    overview.apply(.pullRequest(pullRequest(2, [.checksRunning, .checksNotStarted])))
    #expect(overview.activity(of: task) == "Waits for checks")
    overview.apply(.pullRequest(pullRequest(2, [.reviewNeeded])))
    #expect(overview.activity(of: task) == "Waits for a review on GitHub")
    overview.apply(.pullRequest(pullRequest(2, [.checksRunning, .checksFailed], checks: [.failed])))
    #expect(overview.activity(of: task) == "1 check failed")
}

@Test func needsYouCollectsEverythingThatWaits() {
    var overview = Overview()
    let repository = Repository(
        id: "repository", name: "shop", folder: "/work/shop", github: nil, trust: .undecided,
        setup: nil, suggestedSetup: nil, mainBranch: nil)
    overview.apply(.repository(repository))
    #expect(overview.needsYou.isEmpty)
    overview.apply(.project(project()))
    overview.apply(.pullRequest(pullRequest(1)))
    overview.apply(.pullRequest(pullRequest(2, [.checksRunning])))
    #expect(overview.needsYou.map(\.id) == ["trust-repository", "merge-1"])
    overview.apply(.project(project(archived: true)))
    #expect(overview.needsYou.isEmpty)
}

@Test func quietProjectsLeaveTheSidebar() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    var overview = Overview()
    let quiet = project(updatedAt: Timestamp(now - 8 * 86400))
    overview.apply(.project(quiet))
    #expect(!overview.isActive(quiet, now: now))
    overview.apply(.task(task("a", .needsYou)))
    #expect(overview.isActive(quiet, now: now))
    #expect(overview.status(of: quiet) == .needsYou)
    #expect(overview.isActive(project(updatedAt: Timestamp(now - 86400)), now: now))
}

@Test func removedWorktreesAreForgotten() {
    var overview = Overview()
    func worktree(_ state: WorktreeState) -> Worktree {
        Worktree(
            id: "worktree", projectId: "project", taskId: "a", repositoryId: "repository",
            folder: "/work", branch: "a", state: state, setup: nil,
            createdAt: 0)
    }
    overview.apply(.worktree(worktree(.ready)))
    #expect(overview.worktrees.count == 1)
    overview.apply(.worktree(worktree(.removed)))
    #expect(overview.worktrees.isEmpty)
}

@Test func aFixSaysWhatItIsAbout() {
    func fix(_ state: FixState, _ problems: [FixProblem]) -> String {
        AutomaticFix(state: state, problems: problems, attempt: 2, maxAttempts: 3, chatId: nil)
            .summary
    }
    let check = FixProblem.check(FailedCheck(name: "Tests", url: nil))
    let comment = FixProblem.comment(FixedComment(author: "sam", url: ""))
    #expect(fix(.working, [check]) == "Fixing 1 failed check, attempt 2 of 3")
    #expect(
        fix(.needsYou, [comment, check, .conflicts])
            == "Asks you about 1 failed check, 1 comment by sam, conflicts")
}

@Test func aProjectKnowsWhatRunsInItsTasks() {
    func shell(_ status: WorkStatus) -> Item {
        Item(
            id: "shell", chatId: "task-chat", turnId: nil, parentId: nil, position: 1,
            createdAt: 0,
            content: .shell(
                BackgroundShell(command: "serve", status: status, output: "", exitCode: nil)))
    }
    var overview = Overview()
    let project = project()
    overview.apply(.project(project))
    overview.apply(
        .chat(
            Chat(
                id: "task-chat", projectId: project.id, taskId: "a", title: "", agentId: "fake",
                nextAgentId: nil,
                settings: ChatSettings(model: nil, effort: nil, planFirst: false, fast: false),
                folder: "/", status: .idle, archived: false, context: nil, createdAt: 0,
                updatedAt: 0)))
    overview.apply(.item(shell(.running)))
    #expect(overview.work(inProject: project.id).map(\.id) == ["shell"])
    overview.apply(.item(shell(.succeeded)))
    #expect(overview.work(inProject: project.id).isEmpty)
}

@Test func finishedWorkThatWasNotPushedNeedsTheUser() {
    func worktree(_ state: WorktreeState) -> Worktree {
        Worktree(
            id: "worktree", projectId: "project", taskId: "a", repositoryId: "repository",
            folder: "/work/a", branch: "a", state: state, setup: nil, createdAt: 0)
    }
    var overview = Overview()
    overview.apply(.worktree(worktree(.ready)))
    #expect(overview.needsYou.isEmpty)
    let kept = KeptWorktree(message: "1 commit is not pushed.", snapshot: nil)
    overview.apply(.worktree(worktree(.kept(kept))))
    #expect(overview.needsYou.map(\.id) == ["kept-worktree"])
    overview.apply(.worktree(worktree(.removed)))
    #expect(overview.needsYou.isEmpty)
}

@Test func theSidebarShowsWhatIsGoingOn() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let tasks = [
        task("old", .done, createdAt: 1, updatedAt: Timestamp(now - 2 * 86400)),
        task("finished", .done, createdAt: 2, updatedAt: Timestamp(now - 3600)),
        task("later", createdAt: 3), task("working", .working, createdAt: 4),
        task("asks", .needsYou, createdAt: 5),
    ]
    var overview = Overview()
    for task in tasks { overview.apply(.task(task)) }
    func shown(isOpen: Bool) -> [TaskId] {
        overview.sidebarTasks(in: "project", isOpen: isOpen, now: now).map(\.id)
    }
    #expect(shown(isOpen: true) == ["finished", "later", "working", "asks"])
    #expect(shown(isOpen: false) == ["working", "asks"])

    // The newest is made last, and has to show even behind many that wait.
    for number in 10..<20 {
        overview.apply(.task(task("t\(number)", createdAt: Timestamp(number))))
    }
    overview.apply(.task(task("new", .working, createdAt: 30)))
    let many = shown(isOpen: true)
    #expect(many.count == 8)
    #expect(Set(many).isSuperset(of: ["working", "asks", "new"]))
    #expect(!many.contains("finished"))
}
