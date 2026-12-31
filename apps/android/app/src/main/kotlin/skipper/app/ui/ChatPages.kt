package skipper.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import skipper.app.Screen
import skipper.core.SavedServer
import skipper.core.TaskStage
import skipper.core.isOpen
import skipper.core.name
import skipper.core.stage
import skipper.protocol.*

/** The chat of a project, or one outside projects. */
@Composable
fun ChatPage(chatId: ChatId) {
    val here = place
    val chat = here.overview.chats[chatId] ?: return Missing("This chat is not on the server.")
    val project = chat.projectId?.let { here.overview.projects[it] }
    var showsTasks by rememberSaveable { mutableStateOf(false) }
    Page(here.overview.name(chat), here.session.server.name, {
        if (project != null) TasksButton(project) { showsTasks = true }
        ChatMenu(chat, project)
    }) {
        ChatBody(
            chat, if (project == null) "Give it some work" else "Ask, or give it new work", Modifier.weight(1f))
    }
    if (showsTasks && project != null) Sheet({ showsTasks = false }) { TasksSheet(project) }
}

@Composable
fun Missing(text: String) {
    // Before the first connection nothing is known yet, which is not the same as gone.
    val isLoaded = place.state.serverVersion != null
    Page("", "") { Note(if (isLoaded) text else "Loading…") }
}

@Composable
private fun ChatBody(chat: Chat, prompt: String, modifier: Modifier) {
    val scroll = rememberLazyListState()
    val scope = rememberCoroutineScope()
    Messages(chat, scroll, modifier)
    if (chat.archived) Note("This chat is archived. A new message is still possible.")
    Composer(chat, prompt) { scope.launch { scroll.scrollToItem(0) } }
}

/** The newest message is at the bottom and first in the list, so that the list stays there. */
@Composable
private fun Messages(chat: Chat, scroll: LazyListState, modifier: Modifier) {
    val here = place
    KeepLoaded(chat.id)
    val view by remember(here.session, chat.id) { here.session.chat(chat.id) }.collectAsState()
    val timeline = view.timeline
    val rows = remember(timeline) { timeline?.rows.orEmpty().asReversed() }
    val outgoing = here.state.outgoing.filter { it.chatId == chat.id }.asReversed()
    val requests = here.overview.requests(chat.id).asReversed()
    val project = chat.projectId?.let { here.overview.projects[it] }
    // Repositories that keep this chat's agent from starting.
    val undecided = project?.repositoryIds.orEmpty().mapNotNull { here.overview.repositories[it] }
        .filter { it.trust == RepositoryTrust.Undecided }
    LazyColumn(
        modifier.fillMaxWidth(), scroll, PaddingValues(20.dp, 16.dp), reverseLayout = true,
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.Top),
    ) {
        // Always there, so that new messages come above it and stay in sight.
        item("end") {
            if (chat.status == ChatStatus.Working) Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Spinner(palette.yellow, Modifier.size(16.dp))
                Small("${here.state.agentName(chat.agentId)} is working")
            } else Spacer(Modifier.height(1.dp))
        }
        items(outgoing, { "outgoing-${it.id}" }) { OutgoingView(it) }
        items(requests, { "request-${it.id}" }) { RequestCard(it) }
        items(undecided, { "trust-${it.id}" }) { TrustCard(it) }
        items(rows, { it.id }) { TimelineRowView(it) }
        item("start") {
            val failure = view.failure
            when {
                failure != null -> Small(failure, color = palette.red)
                view.isLoading -> Small("Loading…")
                timeline?.hasMore == true -> OtherButton("Show earlier messages", Modifier.fillMaxWidth()) {
                    here.session.loadOlder(chat.id)
                }
                timeline != null && rows.isEmpty() && outgoing.isEmpty() && requests.isEmpty() && undecided.isEmpty() ->
                    Words("Nothing here yet.", color = palette.muted)
            }
        }
    }
}

@Composable
private fun TasksButton(project: Project, onClick: () -> Unit) {
    val overview = place.overview
    val tasks = overview.tasks(project.id)
    if (tasks.isEmpty()) {
        // The same sheet has more than tasks.
        val hasMore = overview.standingAnswers(project.id).isNotEmpty() ||
            overview.webPages.values.any { it.projectId == project.id } ||
            overview.runningWork.values.any { overview.chats[it.chatId]?.projectId == project.id }
        if (hasMore) TextButton(onClick) { Words("Details", size = 15.sp, weight = FontWeight.SemiBold) }
        return
    }
    val waiting = tasks.count { overview.stage(it) == TaskStage.NeedsYou }
    TextButton(onClick) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            Words("Tasks", size = 15.sp, weight = FontWeight.SemiBold)
            if (waiting > 0) Badge(waiting)
            else Small("${tasks.count { it.status == TaskStatus.Done }}/${tasks.size}")
        }
    }
}

/** Tasks by where they stand, and what runs in the background. */
@Composable
private fun TasksSheet(project: Project) {
    val here = place
    val all = here.overview.tasks(project.id)
    val ids = all.map { it.id }.toSet()
    // A subtask shows below its parent, so only the others are in groups.
    val top = all.filter { it.parentId == null || it.parentId !in ids }
    Words(project.name, Modifier.padding(horizontal = 20.dp), size = 20.sp, weight = FontWeight.SemiBold)
    @Composable
    fun rows(tasks: List<ProjectTask>, depth: Int) {
        for (task in tasks) {
            TaskRow(task, depth > 0) { here.model.open(Screen.TaskScreen(task.id)) }
            // Tasks do not nest this deep. The limit only stops ones that point at each other.
            if (depth < 4) rows(here.overview.subtasks(task.id), depth + 1)
        }
    }
    for (stage in TaskStage.entries) {
        val tasks = top.filter { here.overview.stage(it) == stage }
        if (tasks.isEmpty()) continue
        GroupTitle(stage.title, note = "${tasks.size}")
        rows(tasks, 0)
    }
    val chats = here.overview.chats.values.filter { it.projectId == project.id }.map { it.id }.toSet()
    val work = here.overview.runningWork.values.filter { it.chatId in chats }.sortedBy { it.createdAt }
    val pages = here.overview.webPages.values.filter { it.projectId == project.id }.sortedBy { it.port }
    if (work.isNotEmpty() || pages.isNotEmpty()) GroupTitle("Running now", note = "${work.size + pages.size}")
    for (item in work) {
        val title = when (val content = item.content) {
            is ItemContent.Subagent -> content.data.title
            is ItemContent.Shell -> content.data.command
            else -> continue
        }
        val kind = if (item.content is ItemContent.Subagent) "Subagent" else "In the background"
        ListRow(title, kind, Mark.Working) { here.model.openChat(item.chatId) }
    }
    for (page in pages) WebPageRow(page)
    StandingAnswerList(here.overview.standingAnswers(project.id))
}

/** A web page that runs on the server. */
@Composable
private fun WebPageRow(page: WebPage) {
    val here = place
    val handler = LocalUriHandler.current
    val server = here.session.server
    val note = if (page.onlyLocal) "Only opens on ${server.name} itself" else "Opens in your browser"
    ListRow("Port ${page.port}", note) {
        if (!page.onlyLocal) handler.openUri("http://${server.host}:${page.port}")
    }
}

/** The address without the port. An IPv6 address keeps its brackets. */
private val SavedServer.host get() = address.substringBeforeLast(':')

/** What can be done with a chat or its project besides writing in it. */
@Composable
private fun ChatMenu(chat: Chat, project: Project?) = Box {
    val model = place.model
    var isOpen by remember { mutableStateOf(false) }
    var isRenaming by rememberSaveable { mutableStateOf(false) }
    IconAction(Icons.more, "More") { isOpen = true }
    @Composable
    fun entry(title: String, action: () -> Unit) = DropdownMenuItem({ Words(title) }, {
        isOpen = false
        action()
    })
    DropdownMenu(isOpen, { isOpen = false }) {
        entry("Files") { model.open(Screen.Folder(chat.id, "")) }
        entry("Terminals") { model.open(Screen.Terminals(chat.id)) }
        entry("Rename") { isRenaming = true }
        if (project != null) {
            fun edit(edit: EditProject) = model.perform(Command.EditProject(edit))
            entry(if (project.pinned) "Unpin" else "Pin") { edit(EditProject(project.id, pinned = !project.pinned)) }
            entry(if (project.automaticFixes) "Stop fixing pull requests by itself" else "Fix pull requests by itself") {
                edit(EditProject(project.id, automaticFixes = !project.automaticFixes))
            }
            entry(if (project.archived) "Take out of the archive" else "Archive") {
                edit(EditProject(project.id, archived = !project.archived))
                if (!project.archived) model.back()
            }
        } else {
            entry(if (chat.archived) "Take out of the archive" else "Archive") {
                model.perform(Command.ArchiveChat(ArchiveChat(chat.id, !chat.archived)))
                if (!chat.archived) model.back()
            }
        }
    }
    if (isRenaming) RenameDialog(project?.title ?: chat.title, { isRenaming = false }) { title ->
        model.perform(
            if (project != null) Command.EditProject(EditProject(project.id, title = title))
            else Command.RenameChat(RenameChat(chat.id, title)))
    }
}

@Composable
private fun RenameDialog(title: String, onClose: () -> Unit, rename: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(title) }
    AlertDialog(
        onDismissRequest = onClose,
        title = { Words("Rename", size = 20.sp, weight = FontWeight.SemiBold) },
        text = { Field(text, { text = it }, "Name") },
        confirmButton = {
            TextButton({
                rename(text.trim())
                onClose()
            }, enabled = text.isNotBlank()) { Words("Save", weight = FontWeight.SemiBold) }
        },
        dismissButton = { TextButton(onClose) { Words("Cancel") } })
}

/** One task: its pull requests, its subtasks, and the chat with its agent. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TaskPage(taskId: TaskId) {
    val here = place
    val task = here.overview.tasks[taskId] ?: return Missing("This task is not on the server.")
    val chat = here.overview.chats(taskId).firstOrNull()
    val project = here.overview.projects[task.projectId]
    val ticket = task.ticketId?.let { here.overview.tickets[it] }
    Page(task.title, listOfNotNull(project?.name, ticket?.key).joinToString(" · "), { TaskMenu(task) }) {
        // While the user writes, the messages need the room.
        val showsFacts = chat == null || !WindowInsets.isImeVisible
        if (showsFacts) {
            val modifier = if (chat == null) Modifier.weight(1f) else Modifier.heightIn(max = 300.dp)
            Column(
                modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(top = 10.dp),
                Arrangement.spacedBy(10.dp),
            ) { TaskFacts(task, ticket, hasChat = chat != null) }
        }
        if (chat != null) ChatBody(chat, "Message the agent", Modifier.weight(1f))
    }
}

@Composable
private fun TaskFacts(task: ProjectTask, ticket: Ticket?, hasChat: Boolean) {
    val here = place
    // Closed ones are of no use here, and a merged one only when there is nothing newer.
    val all = here.overview.pullRequests(task.id).filter { it.details?.state != PullRequestState.Closed }
    val shown = all.filter { it.isOpen }.ifEmpty { all.takeLast(1) }
    for (pullRequest in shown) {
        Box(Modifier.padding(horizontal = 16.dp)) { PullRequestCard(pullRequest) }
    }
    for (subtask in here.overview.subtasks(task.id)) {
        TaskRow(subtask) { here.model.open(Screen.TaskScreen(subtask.id)) }
    }
    if (hasChat) {
        if (task.description.isNotEmpty()) Box(Modifier.padding(horizontal = 20.dp)) {
            Fold("What it is about", Icons.question) { MarkdownView(task.description) }
        }
        return
    }
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(16.dp)) {
        if (task.description.isEmpty()) Words("It has no description.", color = palette.muted)
        else MarkdownView(task.description)
        if (ticket != null) WebLink("${ticket.key} in Linear, ${ticket.state.name}", ticket.url)
        if (task.status == TaskStatus.NotStarted) {
            MainButton("Start it", Modifier.fillMaxWidth()) {
                here.model.perform(Command.StartTask(StartTask(task.id)))
            }
        }
    }
}

@Composable
private fun TaskMenu(task: ProjectTask) = Box {
    val model = place.model
    var isOpen by remember { mutableStateOf(false) }
    IconAction(Icons.more, "More") { isOpen = true }
    @Composable
    fun entry(title: String, closed: TaskClosure?) = DropdownMenuItem({ Words(title) }, {
        isOpen = false
        model.perform(Command.CloseTask(CloseTask(task.id, closed)))
    })
    val chat = place.overview.chats(task.id).firstOrNull()
    DropdownMenu(isOpen, { isOpen = false }) {
        if (chat != null) DropdownMenuItem({ Words("Files") }, {
            isOpen = false
            model.open(Screen.Folder(chat.id, ""))
        })
        if (chat != null) DropdownMenuItem({ Words("Terminals") }, {
            isOpen = false
            model.open(Screen.Terminals(chat.id))
        })
        if (task.closed == null) {
            entry("Mark as done", TaskClosure.Done)
            entry("Cancel this task", TaskClosure.Canceled)
        } else entry("Open it again", null)
    }
}
