package skipper.core

import skipper.protocol.*

/** What the app knows about a server, apart from what is said in the chats. */
data class Overview(
    val chats: Map<ChatId, Chat> = emptyMap(),
    val runningTurns: Map<TurnId, Turn> = emptyMap(),
    val openRequests: Map<RequestId, Request> = emptyMap(),
    val openDecisions: Map<DecisionId, Decision> = emptyMap(),
    val projects: Map<ProjectId, Project> = emptyMap(),
    val repositories: Map<RepositoryId, Repository> = emptyMap(),
    val tasks: Map<TaskId, ProjectTask> = emptyMap(),
    val tickets: Map<TicketId, Ticket> = emptyMap(),
    val pullRequests: Map<PullRequestId, PullRequest> = emptyMap(),
    val worktrees: Map<WorktreeId, Worktree> = emptyMap(),
    val webPages: Map<WebPageId, WebPage> = emptyMap(),
    val planLimits: Map<AgentId, PlanLimits> = emptyMap(),
    val services: Map<ServiceId, Service> = emptyMap(),
    /** Subagents and shells, in every chat. */
    val runningWork: Map<ItemId, Item> = emptyMap(),
    val settings: ServerSettings = ServerSettings(agentDefaults = emptyList()),
    val standingAnswers: Map<StandingAnswerId, StandingAnswer> = emptyMap(),
    val terminals: Map<TerminalId, Terminal> = emptyMap(),
) {
    constructor(snapshot: Snapshot) : this(
        chats = snapshot.chats.associateBy { it.id },
        runningTurns = snapshot.runningTurns.associateBy { it.id },
        openRequests = snapshot.openRequests.associateBy { it.id },
        openDecisions = snapshot.openDecisions.associateBy { it.id },
        projects = snapshot.projects.associateBy { it.id },
        repositories = snapshot.repositories.associateBy { it.id },
        tasks = snapshot.tasks.associateBy { it.id },
        tickets = snapshot.tickets.associateBy { it.id },
        pullRequests = snapshot.pullRequests.associateBy { it.id },
        worktrees = snapshot.worktrees.associateBy { it.id },
        webPages = snapshot.webPages.associateBy { it.id },
        planLimits = snapshot.planLimits.associateBy { it.agentId },
        services = snapshot.services.associateBy { it.id },
        runningWork = snapshot.runningWork.associateBy { it.id },
        settings = snapshot.settings,
        standingAnswers = snapshot.standingAnswers.associateBy { it.id },
        terminals = snapshot.terminals.associateBy { it.id },
    )

    /** Items and their text belong to a [Timeline], apart from work that is running. */
    fun applying(change: Change): Overview = when (change) {
        is Change.Chat -> copy(chats = chats + (change.data.id to change.data))
        is Change.Turn -> copy(
            runningTurns = runningTurns.with(change.data.id, change.data.takeIf { it.end == null }))
        is Change.Request -> copy(
            openRequests = openRequests.with(
                change.data.id, change.data.takeIf { it.state is RequestState.Open }))
        is Change.Decision -> copy(
            openDecisions = openDecisions.with(
                change.data.id, change.data.takeIf { it.state is DecisionState.Open }))
        is Change.Project -> copy(projects = projects + (change.data.id to change.data))
        is Change.Repository -> copy(repositories = repositories + (change.data.id to change.data))
        is Change.Task -> copy(tasks = tasks + (change.data.id to change.data))
        is Change.Ticket -> copy(tickets = tickets + (change.data.id to change.data))
        is Change.PullRequest -> copy(pullRequests = pullRequests + (change.data.id to change.data))
        is Change.Worktree -> copy(
            worktrees = worktrees.with(
                change.data.id, change.data.takeIf { it.state !is WorktreeState.Removed }))
        is Change.WebPage -> copy(
            webPages = webPages.with(change.data.id, change.data.takeIf { it.open }))
        is Change.PlanLimits -> copy(planLimits = planLimits + (change.data.agentId to change.data))
        is Change.Service -> copy(services = services + (change.data.id to change.data))
        is Change.Settings -> copy(settings = change.data)
        is Change.Item -> copy(
            runningWork = runningWork.with(change.data.id, change.data.takeIf { it.isRunningWork }))
        is Change.ItemRemoved -> copy(runningWork = runningWork.with(change.data.itemId, null))
        is Change.TextAppended -> when (val item = runningWork[change.data.itemId]) {
            null -> this
            else -> copy(runningWork = runningWork + (item.id to item.appending(change.data.text)))
        }
        is Change.StandingAnswer -> copy(standingAnswers = standingAnswers + (change.data.id to change.data))
        is Change.StandingAnswerRemoved ->
            copy(standingAnswers = standingAnswers.with(change.data.standingAnswerId, null))
        is Change.Terminal -> copy(
            terminals = terminals.with(
                change.data.id, change.data.takeIf { it.state !is TerminalState.Closed }))
    }

    // Chats

    /** Oldest first. */
    val requestsByAge get() = openRequests.values.sortedWith(compareBy({ it.createdAt }, { it.id }))

    fun requests(chatId: ChatId) = requestsByAge.filter { it.chatId == chatId }

    fun isWorking(chatId: ChatId) = runningTurns.values.any { it.chatId == chatId }

    /** Chats outside projects, newest activity first. */
    fun quickChats(archived: Boolean = false) = chats.values
        .filter { it.projectId == null && it.archived == archived }.sortedByDescending { it.updatedAt }

    /** The project's name for its own chat, and the chat's name for any other. */
    fun name(chat: Chat): String {
        val project = chat.projectId?.let { projects[it] }
        return if (project?.chatId == chat.id) project.name else chat.name
    }

    fun work(chatId: ChatId) = runningWork.values.filter { it.chatId == chatId }.sortedBy { it.createdAt }

    // Projects

    /** Pinned ones first, then by newest activity. */
    fun projects(archived: Boolean = false) = projects.values.filter { it.archived == archived }
        .sortedWith(compareByDescending<Project> { it.pinned }.thenByDescending { it.updatedAt })

    private val tasksByAge get() = tasks.values.sortedWith(compareBy({ it.createdAt }, { it.id }))

    fun tasks(projectId: ProjectId) = tasksByAge.filter { it.projectId == projectId }

    fun subtasks(taskId: TaskId) = tasksByAge.filter { it.parentId == taskId }

    /** Newest activity first. */
    fun chats(taskId: TaskId) = chats.values.filter { it.taskId == taskId }.sortedByDescending { it.updatedAt }

    fun pullRequests(taskId: TaskId) = pullRequests.values.filter { it.taskId == taskId }.sortedBy { it.number }

    /** What the user allowed or refused for good in a project, its tasks and its chats. */
    fun standingAnswers(projectId: ProjectId) = standingAnswers {
        when (it) {
            is AnswerPlace.Chat -> chats[it.data]?.projectId == projectId
            is AnswerPlace.Task -> tasks[it.data]?.projectId == projectId
            is AnswerPlace.Project -> it.data == projectId
            is AnswerPlace.Server -> false
        }
    }

    /** Those that no project shows: for the whole server, and for quick chats. */
    val otherStandingAnswers get() = standingAnswers {
        it is AnswerPlace.Server || it is AnswerPlace.Chat && chats[it.data]?.projectId == null
    }

    private fun standingAnswers(isIncluded: (AnswerPlace) -> Boolean) = standingAnswers.values
        .filter { isIncluded(it.place) }.sortedWith(compareBy({ it.givenAt }, { it.id }))

    /** What is going on in a project, as one status. Null when nothing is. */
    fun status(project: Project): TaskStatus? {
        val chats = chats.values.filter { it.projectId == project.id && !it.archived }.map { it.status }
        val tasks = tasks.values.filter { it.projectId == project.id }.map { it.status }
        return when {
            ChatStatus.NeedsYou in chats || ChatStatus.Failed in chats || TaskStatus.NeedsYou in tasks ->
                TaskStatus.NeedsYou
            TaskStatus.ReadyToMerge in tasks -> TaskStatus.ReadyToMerge
            ChatStatus.Working in chats -> TaskStatus.Working
            else -> null
        }
    }

    /**
     * Repositories to decide on, then questions, then decisions, then what can be merged, then
     * finished work that is only on the server.
     */
    val needsYou: List<Attention> get() {
        val active = projects()
        val ids = active.map { it.id }.toSet()
        val undecided = active.flatMap { it.repositoryIds }.distinct().mapNotNull { repositories[it] }
            .filter { it.trust == RepositoryTrust.Undecided }
        return undecided.map { Attention.Trust(it) } +
            requestsByAge.map { Attention.Asked(it) } +
            openDecisions.values.sortedBy { it.createdAt }.map { Attention.Decide(it) } +
            pullRequests.values.filter { it.projectId in ids && it.isReady }.sortedBy { it.updatedAt }
                .map { Attention.Merge(it) } +
            worktrees.values.sortedBy { it.createdAt }.mapNotNull { worktree ->
                (worktree.state as? WorktreeState.Kept)?.let { Attention.Kept(worktree, it.data) }
            }
    }
}

private fun <K, V> Map<K, V>.with(key: K, value: V?): Map<K, V> = when {
    value != null -> this + (key to value)
    key in this -> this - key
    else -> this
}

/** Something that waits for the user. */
sealed interface Attention {
    val id: String

    /** Whether agents may start in a repository. */
    data class Trust(val repository: Repository) : Attention {
        override val id get() = "trust-${repository.id}"
    }
    data class Asked(val request: Request) : Attention {
        override val id get() = "request-${request.id}"
    }
    /** Something that Skipper leaves to the user. */
    data class Decide(val decision: Decision) : Attention {
        override val id get() = "decision-${decision.id}"
    }
    data class Merge(val pullRequest: PullRequest) : Attention {
        override val id get() = "merge-${pullRequest.id}"
    }
    /** A task is over, but some of its work was never pushed. */
    data class Kept(val worktree: Worktree, val kept: KeptWorktree) : Attention {
        override val id get() = "kept-${worktree.id}"
    }
}

/** A chat has no title until its first message. */
val Chat.name get() = title.ifEmpty { "New chat" }
val Project.name get() = title.ifEmpty { "New trip" }

/** A subagent or shell that is running now. */
val Item.isRunningWork get() = when (val content = content) {
    is ItemContent.Subagent -> content.data.status == WorkStatus.Running
    is ItemContent.Shell -> content.data.status == WorkStatus.Running
    else -> false
}
