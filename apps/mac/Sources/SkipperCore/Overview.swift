import Foundation
import SkipperProtocol

/// What the app knows about a server, apart from what is said in the chats.
public struct Overview: Sendable, Equatable {
    public private(set) var chats: [ChatId: Chat] = [:]
    public private(set) var runningTurns: [TurnId: Turn] = [:]
    public private(set) var openRequests: [RequestId: Request] = [:]
    public private(set) var openDecisions: [DecisionId: Decision] = [:]
    public private(set) var projects: [ProjectId: Project] = [:]
    public private(set) var repositories: [RepositoryId: Repository] = [:]
    public private(set) var tasks: [TaskId: ProjectTask] = [:]
    public private(set) var tickets: [TicketId: Ticket] = [:]
    public private(set) var pullRequests: [PullRequestId: PullRequest] = [:]
    public private(set) var worktrees: [WorktreeId: Worktree] = [:]
    public private(set) var terminals: [TerminalId: Terminal] = [:]
    public private(set) var webPages: [WebPageId: WebPage] = [:]
    public private(set) var planLimits: [AgentId: PlanLimits] = [:]
    public private(set) var services: [ServiceId: Service] = [:]
    public private(set) var standingAnswers: [StandingAnswerId: StandingAnswer] = [:]
    /// Subagents and shells, in every chat.
    public private(set) var runningWork: [ItemId: Item] = [:]
    public private(set) var settings = ServerSettings(
        startFolder: nil, startFolders: nil, defaultAgentId: nil, agentDefaults: [])

    public init() {}

    public init(_ snapshot: Snapshot) {
        func byId<Id: Hashable, Value>(
            _ values: [Value], _ id: KeyPath<Value, Id>
        ) -> [Id: Value] {
            Dictionary(values.map { ($0[keyPath: id], $0) }) { $1 }
        }
        chats = byId(snapshot.chats, \.id)
        runningTurns = byId(snapshot.runningTurns, \.id)
        openRequests = byId(snapshot.openRequests, \.id)
        openDecisions = byId(snapshot.openDecisions, \.id)
        projects = byId(snapshot.projects, \.id)
        repositories = byId(snapshot.repositories, \.id)
        tasks = byId(snapshot.tasks, \.id)
        tickets = byId(snapshot.tickets, \.id)
        pullRequests = byId(snapshot.pullRequests, \.id)
        worktrees = byId(snapshot.worktrees, \.id)
        terminals = byId(snapshot.terminals, \.id)
        webPages = byId(snapshot.webPages, \.id)
        planLimits = byId(snapshot.planLimits, \.agentId)
        services = byId(snapshot.services, \.id)
        standingAnswers = byId(snapshot.standingAnswers, \.id)
        runningWork = byId(snapshot.runningWork, \.id)
        settings = snapshot.settings
    }

    /// Items and their text belong to a `Timeline`, apart from work that is running.
    public mutating func apply(_ change: Change) {
        switch change {
        case .chat(let chat): chats[chat.id] = chat
        case .turn(let turn): runningTurns[turn.id] = turn.end == nil ? turn : nil
        case .request(let request):
            openRequests[request.id] = request.state == .open ? request : nil
        case .decision(let decision):
            openDecisions[decision.id] = decision.state == .open ? decision : nil
        case .project(let project): projects[project.id] = project
        case .repository(let repository): repositories[repository.id] = repository
        case .task(let task): tasks[task.id] = task
        case .ticket(let ticket): tickets[ticket.id] = ticket
        case .pullRequest(let pullRequest): pullRequests[pullRequest.id] = pullRequest
        case .worktree(let worktree):
            worktrees[worktree.id] = worktree.state == .removed ? nil : worktree
        case .terminal(let terminal):
            terminals[terminal.id] = terminal.state == .closed ? nil : terminal
        case .planLimits(let limits): planLimits[limits.agentId] = limits
        case .service(let service): services[service.id] = service
        case .settings(let settings): self.settings = settings
        case .standingAnswer(let answer): standingAnswers[answer.id] = answer
        case .standingAnswerRemoved(let gone): standingAnswers[gone.standingAnswerId] = nil
        case .item(let item): runningWork[item.id] = item.isRunningWork ? item : nil
        case .itemRemoved(let gone): runningWork[gone.itemId] = nil
        case .textAppended(let change):
            if let item = runningWork[change.itemId] {
                runningWork[change.itemId] = item.appending(change.text)
            }
        case .webPage(let page): webPages[page.id] = page.open ? page : nil
        }
    }

    // MARK: Chats

    public func requests(in chatId: ChatId) -> [Request] {
        requestsByAge.filter { $0.chatId == chatId }
    }

    /// Oldest first.
    public var requestsByAge: [Request] {
        openRequests.values.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
    }

    public func runningTurn(in chatId: ChatId) -> Turn? {
        runningTurns.values.first { $0.chatId == chatId }
    }

    /// Newest activity first, without archived chats.
    public var chatsByActivity: [Chat] {
        chats.values.filter { !$0.archived }
            .sorted { ($0.updatedAt, $0.id) > ($1.updatedAt, $1.id) }
    }

    /// Chats outside projects.
    public var quickChats: [Chat] { chatsByActivity.filter { $0.projectId == nil } }

    /// Also the archived ones.
    public var allQuickChats: [Chat] {
        chats.values.filter { $0.projectId == nil }
            .sorted { ($0.updatedAt, $0.id) > ($1.updatedAt, $1.id) }
    }

    // MARK: Projects

    /// Newest activity first, without archived projects.
    public var projectsByActivity: [Project] {
        projects.values.filter { !$0.archived }
            .sorted { ($0.updatedAt, $0.id) > ($1.updatedAt, $1.id) }
    }

    /// The project that a chat belongs to.
    public func project(of chat: Chat) -> Project? {
        chat.projectId.flatMap { projects[$0] }
    }

    /// In the order they were made, without those under another task.
    public func tasks(in projectId: ProjectId) -> [ProjectTask] {
        tasksByAge.filter {
            $0.projectId == projectId && $0.parentId.flatMap { tasks[$0] } == nil
        }
    }

    public func subtasks(of taskId: TaskId) -> [ProjectTask] {
        tasksByAge.filter { $0.parentId == taskId }
    }

    /// Tasks followed by their subtasks, with how deep each one is.
    public func taskRows(in projectId: ProjectId) -> [TaskRow] {
        var seen: Set<TaskId> = []
        func rows(_ tasks: [ProjectTask], _ depth: Int) -> [TaskRow] {
            tasks.filter { seen.insert($0.id).inserted }.flatMap {
                [TaskRow(task: $0, depth: depth)] + rows(subtasks(of: $0.id), depth + 1)
            }
        }
        return rows(tasks(in: projectId), 0)
    }

    private var tasksByAge: [ProjectTask] {
        tasks.values.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
    }

    /// Newest activity first.
    public func chats(of taskId: TaskId) -> [Chat] {
        chats.values.filter { $0.taskId == taskId }
            .sorted { ($0.updatedAt, $0.id) > ($1.updatedAt, $1.id) }
    }

    /// Oldest first.
    public func pullRequests(of taskId: TaskId) -> [PullRequest] {
        pullRequests.values.filter { $0.taskId == taskId }.sorted { $0.number < $1.number }
    }

    public func repositories(of project: Project) -> [Repository] {
        project.repositoryIds.compactMap { repositories[$0] }
    }

    /// What is going on in a project, as one status. Nil when nothing is.
    public func status(of project: Project) -> TaskStatus? {
        let chats = self.chats.values.filter { $0.projectId == project.id && !$0.archived }
        let tasks = self.tasks.values.filter { $0.projectId == project.id }.map(\.status)
        if chats.contains(where: { $0.status == .needsYou || $0.status == .failed })
            || tasks.contains(.needsYou)
        {
            return .needsYou
        }
        if tasks.contains(.readyToMerge) { return .readyToMerge }
        return chats.contains { $0.status == .working } ? .working : nil
    }

    // MARK: What needs the user

    /// Repositories to decide on, then questions, then decisions, then what can be merged,
    /// then finished work that is only on the server.
    public var needsYou: [Attention] {
        let projects = projectsByActivity
        let undecided = projects.flatMap(repositories(of:)).filter { $0.trust == .undecided }
        var seen: Set<RepositoryId> = []
        let active = Set(projects.map(\.id))
        let ready = pullRequests.values
            .filter { active.contains($0.projectId) && $0.isReady }
            .sorted { ($0.updatedAt, $0.id) < ($1.updatedAt, $1.id) }
        var all: [Attention] = []
        for repository in undecided where seen.insert(repository.id).inserted {
            all.append(.trust(repository))
        }
        all += requestsByAge.map { .request($0) }
        all += openDecisions.values.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
            .map { .decision($0) }
        all += ready.map { .merge($0) }
        all += worktrees.values.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
            .compactMap { worktree in
                if case .kept(let kept) = worktree.state { .kept(worktree, kept) } else { nil }
            }
        return all
    }
}

public struct TaskRow: Sendable, Equatable, Identifiable {
    public let task: ProjectTask
    public let depth: Int

    public var id: TaskId { task.id }
}

/// Something that waits for the user.
public enum Attention: Sendable, Equatable, Identifiable {
    /// Whether agents may start in a repository.
    case trust(Repository)
    case request(Request)
    /// Something that Skipper leaves to the user.
    case decision(Decision)
    case merge(PullRequest)
    /// A task is over, but some of its work was never pushed.
    case kept(Worktree, KeptWorktree)

    public var id: String {
        switch self {
        case .trust(let repository): "trust-\(repository.id)"
        case .request(let request): "request-\(request.id)"
        case .decision(let decision): "decision-\(decision.id)"
        case .merge(let pullRequest): "merge-\(pullRequest.id)"
        case .kept(let worktree, _): "kept-\(worktree.id)"
        }
    }
}

private let quietAfter: TimeInterval = 7 * 24 * 60 * 60

extension Chat {
    /// Quiet chats leave the sidebar after a week, and return when they need attention.
    public func isActive(now: Date) -> Bool {
        status != .idle || now.timeIntervalSince(updatedAt.date) < quietAfter
    }

    /// A chat has no title until its first message.
    public var name: String { title.isEmpty ? "New chat" : title }
}

extension Project {
    public var name: String { title.isEmpty ? "New \(ProjectWord.one)" : title }
}

extension Overview {
    public func isActive(_ project: Project, now: Date) -> Bool {
        status(of: project) != nil || now.timeIntervalSince(project.updatedAt.date) < quietAfter
    }

    /// The project's name for its own chat, and the chat's name for any other.
    public func name(of chat: Chat) -> String {
        guard let project = project(of: chat), project.chatId == chat.id else { return chat.name }
        return project.name
    }
}

extension Timestamp {
    public var date: Date { Date(timeIntervalSince1970: Double(self) / 1000) }

    public init(_ date: Date) {
        self = UInt64(Swift.max(0, date.timeIntervalSince1970 * 1000))
    }
}
