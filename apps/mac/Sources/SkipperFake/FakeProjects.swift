import Foundation
import SkipperCore
import SkipperProtocol

/// Projects, tasks and pull requests. An agent that finishes a task opens a pull request,
/// which is ready to merge at once.
extension FakeServer {
    // MARK: Commands

    func createProject(_ create: CreateProject) -> CommandOutcome {
        let ticket = create.ticketId.flatMap { id in linear.first { $0.id == id } }
        if create.ticketId != nil, ticket == nil {
            return Self.failed(.notFound, "Linear has no such ticket.")
        }
        if let folder = create.repositoryFolders.first(where: { !$0.hasPrefix("/") }) {
            return Self.failed(.invalid, "\(folder) is not in a git repository.")
        }
        let start = create.startFolder
        if let start, !start.hasPrefix("/") {
            return Self.failed(.invalid, "\(start) is not a folder on the server.")
        }
        let id = addProject(
            title: create.title ?? ticket?.title ?? "", agentId: create.agentId,
            repositoryIds: create.repositoryFolders.map { repository(at: $0) },
            startFolder: start, ticketId: ticket?.id)
        if let ticket {
            set(ticket)
            for child in linear where child.parentId == ticket.id {
                set(child)
                addTask(child.title, in: id, ticketId: child.id)
            }
        }
        return .projectCreated(
            ProjectCreated(projectId: id, chatId: projects[id]?.chatId ?? ""))
    }

    func editProject(_ edit: EditProject) -> CommandOutcome {
        guard let project = projects[edit.projectId] else { return Self.noProject }
        set(
            project.with(
                title: edit.title, agentId: edit.agentId, pinned: edit.pinned,
                archived: edit.archived, automaticFixes: edit.automaticFixes))
        if let archived = edit.archived {
            for chat in chats.values where chat.projectId == project.id {
                set(chat.with(archived: archived))
            }
        }
        return .done
    }

    func addRepository(_ add: AddRepository) -> CommandOutcome {
        guard let project = projects[add.projectId] else { return Self.noProject }
        guard add.folder.hasPrefix("/") else {
            return Self.failed(.invalid, "\(add.folder) is not in a git repository.")
        }
        let id = repository(at: add.folder)
        if !project.repositoryIds.contains(id) {
            set(project.with(repositoryIds: project.repositoryIds + [id]))
        }
        return .repositoryAdded(RepositoryAdded(repositoryId: id))
    }

    /// Only pretends, and is done right away.
    func cloneRepository(_ clone: CloneRepository) -> CommandOutcome {
        let name = clone.address.split(separator: "/").last.map(String.init) ?? "repository"
        guard name != "missing" else {
            return Self.failed(.invalid, "Repository not found.")
        }
        let folder = clone.parent ?? settings.startFolder ?? "/home"
        let clean = name.hasSuffix(".git") ? String(name.dropLast(4)) : name
        return .repositoryCloned(RepositoryCloned(folder: "\(folder)/\(clean)"))
    }

    func removeRepository(_ remove: RemoveRepository) -> CommandOutcome {
        guard let project = projects[remove.projectId] else { return Self.noProject }
        set(
            project.with(
                repositoryIds: project.repositoryIds.filter { $0 != remove.repositoryId }))
        return .done
    }

    func decide(_ decision: TrustRepository) -> CommandOutcome {
        guard let repository = repositories[decision.repositoryId] else {
            return Self.failed(.notFound, "That repository does not exist.")
        }
        set(
            Repository(
                id: repository.id, name: repository.name, folder: repository.folder,
                github: repository.github, trust: decision.trusted ? .trusted : .refused, setup: repository.setup,
                suggestedSetup: repository.suggestedSetup, mainBranch: repository.mainBranch))
        let waiting = projects.values.filter { $0.repositoryIds.contains(repository.id) }
            .map(\.id)
        for chat in chats.values {
            guard let projectId = chat.projectId, waiting.contains(projectId),
                chat.status == .needsYou, !isWaitingForTrust(chat.id), !hasOpenRequest(chat.id)
            else { continue }
            setStatus(.idle, of: chat.id)
            startWorking(in: chat.id)
        }
        return .done
    }

    func createTask(_ create: CreateTask) -> CommandOutcome {
        guard projects[create.projectId] != nil else { return Self.noProject }
        let id = addTask(
            create.title, in: create.projectId, parentId: create.parentId,
            description: create.description, ticketId: create.ticketId)
        return .taskCreated(TaskCreated(taskId: id))
    }

    func editTask(_ edit: EditTask) -> CommandOutcome {
        guard let task = tasks[edit.taskId] else { return Self.noTask }
        set(task.with(title: edit.title, description: edit.description))
        return .done
    }

    func startTask(_ start: StartTask) -> CommandOutcome {
        guard let task = tasks[start.taskId], let project = projects[task.projectId]
        else { return Self.noTask }
        guard task.closed == nil else {
            return Self.failed(.wrongState, "That task is closed.")
        }
        guard !chats.values.contains(where: { $0.taskId == task.id }) else {
            return Self.failed(.wrongState, "That task has already been started.")
        }
        let chatId = addChat(
            title: task.title, agentId: start.agentId ?? project.agentId,
            folder: "/work/tasks/\(task.id)", projectId: project.id, taskId: task.id)
        _ = send(task.title, to: chatId)
        return .chatCreated(ChatCreated(chatId: chatId))
    }

    func closeTask(_ close: CloseTask) -> CommandOutcome {
        guard let task = tasks[close.taskId] else { return Self.noTask }
        set(task.closed(close.closed))
        refresh(task.id)
        return .done
    }

    func mergePullRequest(_ merge: MergePullRequest) -> CommandOutcome {
        guard let pull = pullRequests[merge.pullRequestId], let details = pull.details else {
            return Self.failed(.notFound, "That pull request does not exist.")
        }
        guard details.commit == merge.commit, details.blockers.isEmpty else {
            return Self.failed(.wrongState, "The pull request has changed. Look at it again.")
        }
        set(pull.with(details: details.with(state: .merged)))
        return .done
    }

    func findTickets(_ text: String) -> QueryOutcome {
        guard services[.linear]?.state == .connected else {
            return .failed(Failure(reason: .wrongState, message: "Linear is not connected."))
        }
        let found = linear.filter {
            text.isEmpty
                ? $0.isMine : "\($0.key) \($0.title) \($0.url)".localizedStandardContains(text)
        }
        return .tickets(Tickets(tickets: found))
    }

    private static func failed(_ reason: FailureReason, _ message: String) -> CommandOutcome {
        .failed(Failure(reason: reason, message: message))
    }

    private static let noProject = failed(.notFound, "That project does not exist.")
    private static let noTask = failed(.notFound, "That task does not exist.")

    // MARK: The work

    /// No agent starts while the user has not decided about one of the repositories.
    func isWaitingForTrust(_ chatId: ChatId) -> Bool {
        guard let project = chats[chatId]?.projectId.flatMap({ projects[$0] })
        else { return false }
        return project.repositoryIds.contains { repositories[$0]?.trust == .undecided }
    }

    /// The agent of a task opens a pull request when it is done.
    func finishedWork(in chatId: ChatId) {
        guard let taskId = chats[chatId]?.taskId, let task = tasks[taskId],
            !pullRequests.values.contains(where: { $0.taskId == taskId }),
            let repository = projects[task.projectId]?.repositoryIds.first
                .flatMap({ repositories[$0] })
        else { return }
        addPullRequest(
            number: UInt32(pullRequests.count + 1), for: task, in: repository,
            checks: [Check(name: "Tests", status: .passed, url: nil, required: true)],
            blockers: [])
    }

    /// Works out a task's status, a little simpler than a real server does.
    func refresh(_ taskId: TaskId) {
        guard let task = tasks[taskId] else { return }
        let chats = self.chats.values.filter { $0.taskId == taskId }
        let details = pullRequests.values.filter { $0.taskId == taskId }.compactMap(\.details)
        let open = details.filter { $0.state == .open }
        let status: TaskStatus =
            if let closed = task.closed {
                closed == .done ? .done : .canceled
            } else if chats.contains(where: { $0.status == .needsYou || $0.status == .failed }) {
                .needsYou
            } else if chats.contains(where: { $0.status == .working }) {
                .working
            } else if !open.isEmpty {
                open.allSatisfy(\.blockers.isEmpty) ? .readyToMerge : .inReview
            } else if details.contains(where: { $0.state == .merged }) {
                .done
            } else {
                chats.isEmpty ? .notStarted : .paused
            }
        if status != task.status { set(task.with(status: status)) }
    }

    // MARK: State

    @discardableResult
    func addProject(
        title: String, agentId: AgentId, repositoryIds: [RepositoryId],
        startFolder: String? = nil, ticketId: TicketId? = nil,
        pinned: Bool = false, updatedAt: Timestamp? = nil, context: ContextUsage? = nil
    ) -> ProjectId {
        let id = UUID().uuidString
        let chatId = addChat(
            title: title, agentId: agentId, folder: "/work/projects/\(id)", projectId: id,
            updatedAt: updatedAt, context: context)
        set(
            Project(
                id: id, title: title, chatId: chatId, agentId: agentId,
                repositoryIds: repositoryIds, startFolder: startFolder, ticketId: ticketId,
                pinned: pinned,
                archived: false, automaticFixes: true, createdAt: updatedAt ?? now,
                updatedAt: updatedAt ?? now))
        return id
    }

    @discardableResult
    func addTask(
        _ title: String, in projectId: ProjectId, parentId: TaskId? = nil,
        description: String = "", ticketId: TicketId? = nil, progress: String? = nil
    ) -> TaskId {
        // Tasks are listed by age, and several can be made within a millisecond.
        let createdAt = Timestamp(tasks.count) + 1
        let task = ProjectTask(
            id: UUID().uuidString, projectId: projectId, parentId: parentId, title: title,
            description: description, ticketId: ticketId, status: .notStarted,
            progress: progress, closed: nil, createdAt: createdAt, updatedAt: now)
        set(task)
        return task.id
    }

    func addPullRequest(
        number: UInt32, for task: ProjectTask, in repository: Repository, checks: [Check],
        blockers: [MergeBlocker], state: PullRequestState = .open,
        fix: AutomaticFix? = nil
    ) {
        let place =
            repository.github
            ?? GitHubRepository(host: "github.com", name: "example/\(repository.name)")
        set(
            PullRequest(
                id: UUID().uuidString, projectId: task.projectId, taskId: task.id,
                repository: place, number: number,
                url: "https://\(place.host)/\(place.name)/pull/\(number)",
                details: PullRequestDetails(
                    title: task.title, state: state, draft: false, outsider: nil,
                    branch: "task-\(number)",
                    targetBranch: "main", commit: "abc\(number)", checks: checks,
                    openComments: [], blockers: blockers, mergeMethods: [.squash, .merge],
                    defaultMergeMethod: .squash), problem: nil, merge: nil, fix: fix, outsideMerge: nil,
                updatedAt: now))
    }

    /// The repository in a folder, which is new to the server at first.
    func repository(at folder: String, trust: RepositoryTrust = .undecided) -> RepositoryId {
        if let known = repositories.values.first(where: { $0.folder == folder }) {
            return known.id
        }
        let name = folder.split(separator: "/").last.map(String.init) ?? folder
        let repository = Repository(
            id: UUID().uuidString, name: name, folder: folder,
            github: GitHubRepository(host: "github.com", name: "example/\(name)"), trust: trust,
            setup: nil, suggestedSetup: nil, mainBranch: nil)
        set(repository)
        return repository.id
    }

    func set(_ project: Project) {
        projects[project.id] = project
        publish(.project(project))
    }

    func set(_ repository: Repository) {
        repositories[repository.id] = repository
        publish(.repository(repository))
    }

    func set(_ task: ProjectTask) {
        tasks[task.id] = task
        publish(.task(task))
    }

    func set(_ ticket: Ticket) {
        tickets[ticket.id] = ticket
        publish(.ticket(ticket))
    }

    func set(_ pullRequest: PullRequest) {
        pullRequests[pullRequest.id] = pullRequest
        publish(.pullRequest(pullRequest))
        if let taskId = pullRequest.taskId { refresh(taskId) }
    }

    func set(_ service: Service) {
        services[service.id] = service
        publish(.service(service))
    }
}

extension Project {
    fileprivate func with(
        title: String? = nil, agentId: AgentId? = nil, repositoryIds: [RepositoryId]? = nil,
        pinned: Bool? = nil, archived: Bool? = nil, automaticFixes: Bool? = nil
    ) -> Project {
        Project(
            id: id, title: title ?? self.title, chatId: chatId,
            agentId: agentId ?? self.agentId, repositoryIds: repositoryIds ?? self.repositoryIds,
            startFolder: startFolder, ticketId: ticketId, pinned: pinned ?? self.pinned,
            archived: archived ?? self.archived,
            automaticFixes: automaticFixes ?? self.automaticFixes,
            createdAt: createdAt, updatedAt: updatedAt)
    }
}

extension ProjectTask {
    fileprivate func with(
        title: String? = nil, description: String? = nil, status: TaskStatus? = nil
    ) -> ProjectTask {
        ProjectTask(
            id: id, projectId: projectId, parentId: parentId, title: title ?? self.title,
            description: description ?? self.description, ticketId: ticketId,
            status: status ?? self.status, progress: progress, closed: closed,
            createdAt: createdAt, updatedAt: updatedAt)
    }

    fileprivate func closed(_ closed: TaskClosure?) -> ProjectTask {
        ProjectTask(
            id: id, projectId: projectId, parentId: parentId, title: title,
            description: description, ticketId: ticketId, status: status, progress: progress,
            closed: closed, createdAt: createdAt, updatedAt: updatedAt)
    }
}

extension PullRequest {
    fileprivate func with(details: PullRequestDetails) -> PullRequest {
        PullRequest(
            id: id, projectId: projectId, taskId: taskId, repository: repository, number: number,
            url: url, details: details, problem: problem, merge: merge, fix: fix,
            outsideMerge: outsideMerge, updatedAt: updatedAt)
    }
}

extension PullRequestDetails {
    fileprivate func with(state: PullRequestState) -> PullRequestDetails {
        PullRequestDetails(
            title: title, state: state, draft: draft, outsider: outsider, branch: branch,
            targetBranch: targetBranch, commit: commit, checks: checks, openComments: openComments, blockers: blockers,
            mergeMethods: mergeMethods, defaultMergeMethod: defaultMergeMethod)
    }
}
