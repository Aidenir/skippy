import SkipperProtocol

extension StandingAnswer {
    /// Such as "Merge ready pull requests without asking".
    public var summary: String {
        allowed ? "\(action.deed) without asking" : "Ask before: \(action.deed.lowercasingFirst)"
    }
}

extension AskedFirst {
    fileprivate var deed: String {
        switch self {
        case .merge: "Merge ready pull requests"
        case .pushToMainBranch: "Push to the main branch"
        case .changeBranchRules: "Change the rules that protect a branch"
        case .relatedTickets: "Start related tickets"
        case .widerScope: "Widen the \(ProjectWord.one), such as with another repository"
        case .moreFixAttempts: "Go on after the usual number of failed fixes"
        case .replyToReviewers: "Reply to reviewers"
        case .paidUsage: "Work past the plan’s limit, which can cost extra"
        }
    }
}

extension String {
    fileprivate var lowercasingFirst: String { prefix(1).lowercased() + dropFirst() }
}

extension Overview {
    /// Such as "in this project". Nil when the place is gone.
    public func name(of place: AnswerPlace) -> String? {
        switch place {
        case .chat(let id): chats[id].map { "in “\(name(of: $0))”" }
        case .task(let id): tasks[id].map { "for “\($0.title)”" }
        case .project(let id): projects[id].map { "in “\($0.name)”" }
        case .server: "everywhere on this server"
        }
    }

    /// What the user allowed or refused for good in a project, its tasks and its chats.
    public func standingAnswers(in projectId: ProjectId) -> [StandingAnswer] {
        answers { place in
            switch place {
            case .chat(let id): chats[id]?.projectId == projectId
            case .task(let id): tasks[id]?.projectId == projectId
            case .project(let id): id == projectId
            case .server: false
            }
        }
    }

    /// Those that no project shows: for the whole server, and for quick chats.
    public var otherStandingAnswers: [StandingAnswer] {
        answers { place in
            switch place {
            case .chat(let id): chats[id]?.projectId == nil
            case .task, .project: false
            case .server: true
            }
        }
    }

    private func answers(where isIncluded: (AnswerPlace) -> Bool) -> [StandingAnswer] {
        standingAnswers.values.filter { isIncluded($0.place) }
            .sorted { ($0.givenAt, $0.id) < ($1.givenAt, $1.id) }
    }
}
