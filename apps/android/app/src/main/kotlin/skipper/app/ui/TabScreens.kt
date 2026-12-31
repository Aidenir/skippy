package skipper.app.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.delay
import skipper.app.Confirmation
import skipper.app.Screen
import skipper.core.Status
import skipper.core.activity
import skipper.core.count
import skipper.core.elapsed
import skipper.core.limit
import skipper.core.name
import skipper.core.shortDuration
import skipper.protocol.*

@Composable
fun NeedsYouTab() {
    val here = place
    val waiting = here.overview.needsYou
    val working = here.overview.chats.values
        .filter { it.status == ChatStatus.Working && !it.archived }.sortedByDescending { it.updatedAt }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        if (waiting.isEmpty()) item("empty") {
            val isLoaded = here.state.serverVersion != null
            if (isLoaded || here.state.status != Status.Connecting) {
                Note(
                    if (here.overview.chats.isEmpty() && isLoaded)
                        "Nothing yet. Start a project or a chat, and what your agents ask shows up here."
                    else "Nothing needs you right now.")
            }
        }
        items(waiting, { it.id }) {
            Box(Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) { AttentionCard(it) }
        }
        if (working.isNotEmpty()) {
            item("working") { GroupTitle("Working now") }
            items(working, { "chat-${it.id}" }) { ChatRow(it) }
        }
    }
}

/** A chat in a list, with the project or task it belongs to. */
@Composable
private fun ChatRow(chat: Chat) {
    val here = place
    val task = chat.taskId?.let { here.overview.tasks[it] }
    val project = chat.projectId?.let { here.overview.projects[it] }
    val note = listOfNotNull(
        here.state.agentName(chat.agentId), project?.name?.takeIf { task != null || project.chatId != chat.id },
        task?.progress?.ifEmpty { null }).joinToString(" · ")
    ListRow(task?.title ?: here.overview.name(chat), note, chat.status.mark, palette.agent(chat.agentId)) {
        here.model.openChat(chat.id)
    }
}

@Composable
fun ProjectsTab() {
    val here = place
    val projects = here.overview.projects()
    val archived = here.overview.projects(archived = true)
    var showsArchived by rememberSaveable { mutableStateOf(false) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        val limits = here.state.agents.mapNotNull { here.overview.planLimits[it.id] }
        items(limits, { "limits-${it.agentId}" }) { UsageMeter(it) }
        if (projects.isEmpty()) item("empty") {
            Note("A project splits a goal or a Linear ticket into tasks, and keeps track of them and their pull requests.")
        }
        items(projects, { it.id }) { ProjectRow(it) }
        if (archived.isNotEmpty()) {
            item("archived") { ArchivedLink(archived.size, showsArchived) { showsArchived = !showsArchived } }
            if (showsArchived) items(archived, { it.id }) { ProjectRow(it) }
        }
    }
}

@Composable
fun ArchivedLink(number: Int, isOpen: Boolean, onClick: () -> Unit) = Box(Modifier.padding(20.dp, 8.dp)) {
    LinkText(if (isOpen) "Hide archived" else "$number archived", palette.muted, onClick)
}

@Composable
private fun ProjectRow(project: Project) {
    val here = place
    val tasks = here.overview.tasks(project.id)
    val done = tasks.count { it.status == TaskStatus.Done }
    val note = listOfNotNull(
        project.ticketId?.let { here.overview.tickets[it]?.key },
        if (tasks.isEmpty()) "No tasks yet" else "$done of ${count(tasks.size, "task")} done",
        if (project.pinned) "Pinned" else null).joinToString(" · ")
    ListRow(project.name, note, here.overview.status(project)?.mark) {
        here.model.open(Screen.ChatScreen(project.chatId))
    }
}

@Composable
fun ChatsTab() {
    val here = place
    val chats = here.overview.quickChats()
    val archived = here.overview.quickChats(archived = true)
    var showsArchived by rememberSaveable { mutableStateOf(false) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        if (chats.isEmpty()) item("empty") { Note("Chats outside a project show up here. They are good for quick work.") }
        items(chats, { it.id }) { ChatRow(it) }
        if (archived.isNotEmpty()) {
            item("archived") { ArchivedLink(archived.size, showsArchived) { showsArchived = !showsArchived } }
            if (showsArchived) items(archived, { it.id }) { ChatRow(it) }
        }
    }
}

/**
 * Both limits of a subscription: the ring is the week and the bar is the session. The mark on
 * each shows how much of the period has passed.
 */
@Composable
private fun UsageMeter(limits: PlanLimits) {
    val here = place
    val now by produceState(System.currentTimeMillis()) {
        while (true) {
            delay(60_000)
            value = System.currentTimeMillis()
        }
    }
    val color = palette.agent(limits.agentId)
    val name = here.state.agentName(limits.agentId)
    val week = limits.limit(PlanLimitKind.Weekly)
    val session = limits.limit(PlanLimitKind.Session)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 5.dp)
            .border(1.dp, color.copy(alpha = 0.4f), RoundedCornerShape(14.dp)).padding(14.dp),
        Arrangement.spacedBy(10.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            WeekRing(week, now, color)
            Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Words(name, Modifier.weight(1f), size = 15.sp, weight = FontWeight.Medium)
                    if (limits.usesPaidExtra) Small("Costs extra now", color = palette.orange)
                    else Small(resets("Week resets", week, now) ?: "No weekly limit")
                }
                Row {
                    Small("Session ${session?.let(::percent).orEmpty()}", Modifier.weight(1f))
                    Small(resets("Resets", session, now) ?: "No limit")
                }
                if (session != null) SessionBar(session, now, color)
            }
        }
        (limits.automaticWork as? AutomaticWork.Paused)?.let { PauseRow(limits.agentId, name, it.data) }
    }
}

private val PlanLimit.used get() = (usedPercent / 100).toFloat().coerceIn(0f, 1f)

private fun percent(limit: PlanLimit) = "${Math.round(limit.usedPercent)}%"

private fun resets(words: String, limit: PlanLimit?, now: Long): String? = limit?.let {
    val at = it.resetsAt ?: return@let ""
    "$words in ${shortDuration(at.toLong() - now)}"
}

@Composable
private fun WeekRing(week: PlanLimit?, now: Long, color: androidx.compose.ui.graphics.Color) =
    Box(Modifier.size(46.dp), Alignment.Center) {
        val (track, mark) = palette.track to palette.text
        Canvas(Modifier.fillMaxSize()) {
            val width = 4.dp.toPx()
            val area = Size(size.width - width, size.height - width)
            val corner = Offset(width / 2, width / 2)
            drawArc(track, 0f, 360f, false, corner, area, style = Stroke(width))
            if (week == null) return@Canvas
            drawArc(color, -90f, 360 * week.used, false, corner, area, style = Stroke(width))
            week.elapsed(now)?.let {
                rotate(it * 360) {
                    drawLine(
                        mark, Offset(center.x, -1.dp.toPx()), Offset(center.x, width + 1.dp.toPx()), 2.5.dp.toPx(),
                        StrokeCap.Round)
                }
            }
        }
        if (week != null) Words(percent(week), size = 12.sp, weight = FontWeight.Medium)
    }

@Composable
private fun SessionBar(limit: PlanLimit, now: Long, color: androidx.compose.ui.graphics.Color) {
    val (track, mark) = palette.track to palette.text
    Canvas(Modifier.fillMaxWidth().height(12.dp)) {
        val y = size.height / 2
        val width = 4.dp.toPx()
        // Round ends stick out by half the width.
        fun point(share: Float) = Offset(width / 2 + (size.width - width) * share, y)
        drawLine(track, point(0f), point(1f), width, StrokeCap.Round)
        if (limit.used > 0) drawLine(color, point(0f), point(limit.used), width, StrokeCap.Round)
        limit.elapsed(now)?.let {
            val x = point(it).x
            drawLine(mark, Offset(x, 1.dp.toPx()), Offset(x, size.height - 1.dp.toPx()), 2.5.dp.toPx(), StrokeCap.Round)
        }
    }
}

/** Says that nothing starts by itself while the plan is used up, and lets the user go on. */
@Composable
private fun PauseRow(agentId: AgentId, name: String, pause: PausedWork) {
    val model = place.model
    val until = pause.until?.let { Date(it.toLong()) }
    val time = until?.let {
        val isSoon = it.time - System.currentTimeMillis() < 20 * 3_600_000
        if (isSoon) DateFormat.getTimeInstance(DateFormat.SHORT).format(it)
        else DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(it)
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Small(
            if (time == null) "Automatic work is paused" else "Paused until $time", Modifier.weight(1f), palette.orange)
        LinkText("Go on…") {
            model.confirmation = Confirmation(
                "Go on although the plan with $name is used up?",
                "Agents go on by themselves until the limit resets. That can cost extra.", "Go on",
            ) { model.perform(Command.ContinueAutomaticWork(ContinueAutomaticWork(agentId))) }
        }
    }
}

/** One task in a list, with what it does or waits for. */
@Composable
fun TaskRow(task: ProjectTask, isSubtask: Boolean = false, onOpen: () -> Unit) {
    val here = place
    val agentId = here.overview.chats(task.id).firstOrNull()?.agentId
    val open = here.overview.pullRequests(task.id).filter { it.details?.state != PullRequestState.Closed }
    val note = listOfNotNull(
        open.lastOrNull()?.let { "#${it.number}" }, here.overview.activity(task),
        task.ticketId?.let { here.overview.tickets[it]?.key }).joinToString(" · ")
    ListRow(
        task.title, note.ifEmpty { null }, task.status.mark, agentId?.let { palette.agent(it) },
        indent = if (isSubtask) 24.dp else 0.dp, onClick = onOpen)
}
