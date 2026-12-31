import SkipperProtocol

/// Where a task stands for the user, in the order that matters most to them.
public enum TaskStage: CaseIterable, Sendable {
    case needsYou, working, waiting, notStarted, done

    public var title: String {
        switch self {
        case .needsYou: "Needs you"
        case .working: "Working"
        case .waiting: "Waiting"
        case .notStarted: "Not started"
        case .done: "Done"
        }
    }
}

extension Overview {
    /// A task only needs the user when it cannot go on without them. One that waits for checks
    /// or for a merge that was already asked for does not.
    public func group(of task: ProjectTask) -> TaskStage {
        switch task.status {
        case .needsYou: .needsYou
        case .readyToMerge:
            pullRequests(of: task.id).contains(where: \.isReady)
                || !subtasks(of: task.id).isEmpty ? .needsYou : .waiting
        case .working: .working
        case .inReview, .paused: .waiting
        case .notStarted: .notStarted
        case .done, .canceled: .done
        }
    }

    /// The groups that have tasks. Each keeps the order of the tasks.
    public func grouped(_ tasks: [ProjectTask]) -> [(group: TaskStage, tasks: [ProjectTask])] {
        let groups = Dictionary(grouping: tasks, by: group(of:))
        return TaskStage.allCases.compactMap { group in groups[group].map { (group, $0) } }
    }

    /// One line on what a task does or waits for. Nil when its group already says it.
    public func activity(of task: ProjectTask) -> String? {
        let progress = task.progress.flatMap { $0.isEmpty ? nil : $0.asSentence }
        switch task.status {
        case .needsYou: return question(about: task) ?? "Its agent could not go on"
        case .readyToMerge:
            return group(of: task) == .needsYou ? "Ready to merge" : "Merging"
        case .working: return progress
        case .inReview:
            let open = pullRequests(of: task.id).filter(\.isOpen)
            // The one that is furthest from being merged holds up the task.
            let slowest = open.first { !$0.isReady }
            if let fix = slowest?.fix { return fix.summary }
            return slowest?.reason ?? progress
        case .paused: return progress.map { "Paused. Last: \($0)" } ?? "Paused"
        case .canceled: return "Canceled"
        case .notStarted, .done: return nil
        }
    }

    private func question(about task: ProjectTask) -> String? {
        let asked = chats(of: task.id).flatMap { requests(in: $0.id) }.first
        switch asked?.content {
        case .permission(let permission): return "Asks: \(permission.title)"
        case .questions(let questions): return questions.questions.first?.text
        case .plan: return "Has a plan for you to read"
        case nil:
            let waits = subtasks(of: task.id).contains { $0.status == .needsYou }
            return waits ? "A subtask needs you" : nil
        }
    }
}

extension PullRequest {
    /// What it waits for, as a sentence.
    fileprivate var reason: String {
        guard problem == nil, merge != .requested, let details else { return summary.asSentence }
        let blockers = Set(details.blockers)
        // These take care of themselves, unless something else is wrong as well.
        if !blockers.isEmpty, blockers.isSubset(of: [.checksRunning, .checksNotStarted, .unknown]) {
            return "Waits for checks"
        }
        if blockers == [.reviewNeeded] { return "Waits for a review on GitHub" }
        return summary.asSentence
    }
}
