import Foundation
import SkipperProtocol

extension PullRequest {
    public var isOpen: Bool { details.map { $0.state == .open } ?? true }

    /// It can be merged, and the user has not asked for that yet.
    public var isReady: Bool {
        guard let details, details.state == .open, details.blockers.isEmpty, problem == nil
        else { return false }
        return merge != .requested
    }

    public var title: String { details?.title ?? "Pull request #\(number)" }

    /// Where it stands, such as "ready to merge" or "2 checks failed".
    public var summary: String {
        if problem != nil { return "cannot be read" }
        guard let details else { return "just opened" }
        switch details.state {
        case .merged: return "merged"
        case .closed: return "closed"
        case .open: break
        }
        if merge == .requested { return "merging" }
        guard let first = details.blockers.min(by: { $0.weight < $1.weight }) else {
            return "ready to merge"
        }
        return details.words(for: first)
    }

    /// Everything that keeps it from being merged, the most pressing first.
    public var reasonsToWait: [String] {
        guard let details, details.state == .open else { return [] }
        return details.blockers.sorted { $0.weight < $1.weight }.map(details.words(for:))
    }
}

extension PullRequestDetails {
    fileprivate func words(for blocker: MergeBlocker) -> String {
        switch blocker {
        case .checksFailed:
            count(checks.filter { $0.status == .failed }.count, "check failed", "checks failed")
        case .conflicts: "has conflicts"
        case .changesRequested: "changes requested"
        case .openComments: count(openComments.count, "open comment", "open comments")
        case .checksRunning: "checks running"
        case .checksNotStarted: "checks have not started"
        case .reviewNeeded: "needs a review"
        case .behindTarget: "behind \(targetBranch)"
        case .draft: "draft"
        case .fromOutside: "from someone outside"
        case .otherRule: "a rule on GitHub blocks it"
        case .unknown: "GitHub is checking it"
        }
    }

    /// Such as "11 of 12 checks passed". Nil without checks.
    public var checksSummary: String? {
        guard !checks.isEmpty else { return nil }
        let passed = checks.filter { $0.status == .passed }.count
        return "\(passed) of \(count(checks.count, "check", "checks")) passed"
    }
}

extension String {
    /// With a capital first letter.
    public var asSentence: String { prefix(1).uppercased() + String(dropFirst()) }
}

/// Such as "1 check" and "2 checks".
public func count(_ number: Int, _ one: String, _ many: String) -> String {
    "\(number) \(number == 1 ? one : many)"
}

extension MergeBlocker {
    /// What the user or an agent has to act on comes before what only takes time.
    fileprivate var weight: Int {
        switch self {
        case .checksFailed: 0
        case .conflicts: 1
        case .changesRequested: 2
        case .openComments: 3
        case .checksRunning: 4
        case .checksNotStarted: 5
        case .reviewNeeded: 6
        case .behindTarget: 7
        case .draft: 8
        case .fromOutside: 9
        case .otherRule: 10
        case .unknown: 11
        }
    }
}

extension Overview {
    /// One line about where a task stands, such as "#12, ready to merge".
    public func detail(of task: ProjectTask) -> String {
        switch task.status {
        case .needsYou: return "needs you"
        case .notStarted: return "not started"
        case .canceled: return "canceled"
        case .working:
            if let progress = task.progress, !progress.isEmpty { return progress }
        case .paused, .inReview, .readyToMerge, .done: break
        }
        let all = pullRequests(of: task.id)
        if let shown = all.last(where: \.isOpen) ?? all.last {
            return "#\(shown.number), \(shown.summary)"
        }
        switch task.status {
        case .working: return "working"
        case .paused: return "paused"
        case .inReview: return "in review"
        case .readyToMerge: return "ready to merge"
        default: return "done"
        }
    }
}

extension ServiceState {
    /// In words for the user.
    public var summary: String {
        switch self {
        case .unknown: "Not checked yet"
        case .connected: "Connected"
        case .notInstalled: "Not installed on the server"
        case .signedOut: "Not connected"
        case .signInRejected: "The sign-in no longer works"
        case .limitReached(let limit):
            limit.until.map {
                "Too many requests. Goes on at \($0.date.formatted(date: .omitted, time: .shortened))"
            } ?? "Too many requests. Goes on later"
        case .unreachable: "Does not answer. The server keeps trying"
        }
    }
}
