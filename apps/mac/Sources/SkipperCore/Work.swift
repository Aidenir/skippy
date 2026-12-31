import SkipperProtocol

extension Item {
    /// A subagent or shell that is running now.
    public var isRunningWork: Bool {
        switch content {
        case .subagent(let subagent): subagent.status == .running
        case .shell(let shell): shell.status == .running
        default: false
        }
    }
}

extension Overview {
    /// What runs in one chat.
    public func work(inChat chatId: ChatId) -> [Item] {
        sorted(runningWork.values.filter { $0.chatId == chatId })
    }

    /// What runs in a project's own chat and in those of its tasks.
    public func work(inProject projectId: ProjectId) -> [Item] {
        sorted(runningWork.values.filter { chats[$0.chatId]?.projectId == projectId })
    }

    private func sorted(_ items: [Item]) -> [Item] {
        items.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
    }
}

extension AutomaticFix {
    /// Such as "Fixing 1 failed check, attempt 2 of 3".
    public var summary: String {
        switch state {
        case .waiting: "Will be fixed: \(what)"
        case .working: "Fixing \(what), attempt \(attempt) of \(maxAttempts)"
        case .checking: "Fixed \(what), waits for GitHub"
        case .needsYou: "Asks you about \(what)"
        case .stopped: "Left as it is: \(what)"
        }
    }

    private var what: String {
        var checks = 0
        var authors: [String] = []
        var parts: [String] = []
        for problem in problems {
            switch problem {
            case .check: checks += 1
            case .comment(let comment): authors.append(comment.author)
            case .conflicts: parts.append("conflicts")
            }
        }
        if !authors.isEmpty {
            // More names than one make the line too long.
            let by = Set(authors).count == 1 ? " by \(authors[0])" : ""
            parts.insert(count(authors.count, "comment", "comments") + by, at: 0)
        }
        if checks > 0 { parts.insert(count(checks, "failed check", "failed checks"), at: 0) }
        return parts.isEmpty ? "its problems" : parts.joined(separator: ", ")
    }
}
