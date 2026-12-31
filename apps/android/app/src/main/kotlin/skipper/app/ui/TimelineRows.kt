package skipper.app.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import skipper.core.OutgoingMessage
import skipper.core.TimelineRow
import skipper.core.summary
import skipper.protocol.*

@Composable
fun TimelineRowView(row: TimelineRow) {
    when (row) {
        is TimelineRow.UserMessage -> UserMessageView(row.item, row.message)
        is TimelineRow.AgentMessage -> Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
            MarkdownView(row.message.text)
            BlocksView(row.message.attachments)
        }
        is TimelineRow.Activity -> ActivityView(row.items)
        is TimelineRow.Subagent -> Fold(row.subagent.title, Icons.people, row.subagent.status) {
            for (inner in row.rows) TimelineRowView(inner)
        }
        is TimelineRow.EarlierSubagent -> Fold("A subagent that started earlier", Icons.people) {
            for (inner in row.rows) TimelineRowView(inner)
        }
        is TimelineRow.Shell -> Fold(row.shell.command, Icons.terminal, row.shell.status) {
            CodeView(row.shell.output.ifEmpty { "No output yet" })
        }
        is TimelineRow.Notice -> Small(
            row.notice.text, color = if (row.notice.level == NoticeLevel.Error) palette.red else palette.muted)
        is TimelineRow.AgentSwitch -> AgentSwitchView(row.change)
        is TimelineRow.StandingAnswer -> {
            val summary = row.note.answer.summary
            Small(if (row.note.removed) "No longer holds: $summary" else "From now on: $summary")
        }
        is TimelineRow.Answered -> AnsweredView(row.request, row.answer)
        is TimelineRow.Stopped -> Small(listOfNotNull(reason(row.end), row.end.message).joinToString(" "))
    }
}

private fun reason(end: TurnEnd): String? = when (end.reason) {
    TurnEndReason.Finished -> null
    TurnEndReason.Interrupted -> "You stopped the agent."
    TurnEndReason.MaxTokens -> "The agent stopped because its answer became too long."
    TurnEndReason.MaxRequests -> "The agent stopped because it took too many steps."
    TurnEndReason.Refused -> "The agent declined to go on."
    TurnEndReason.Failed -> "The agent ran into an error."
    TurnEndReason.AgentLost -> "The agent quit unexpectedly."
}

/** A line that opens to show more. Closed at first. */
@Composable
fun Fold(
    title: String, icon: ImageVector, status: WorkStatus? = null, content: @Composable ColumnScope.() -> Unit,
) = Column(Modifier.fillMaxWidth()) {
    var isOpen by rememberSaveable { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().clickable { isOpen = !isOpen }.heightIn(min = 40.dp)
            .semantics { stateDescription = if (isOpen) "Open" else "Closed" },
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        if (status == WorkStatus.Running) Spinner(palette.yellow, Modifier.size(16.dp))
        else Icon(icon, null, Modifier.size(18.dp), palette.muted)
        Small(title, Modifier.weight(1f, fill = false), maxLines = 1)
        if (status == WorkStatus.Failed) Small("failed", color = palette.red)
        if (status == WorkStatus.Stopped) Small("stopped")
        Icon(Icons.right, null, Modifier.size(14.dp).rotate(if (isOpen) 90f else 0f), palette.muted)
    }
    if (isOpen) {
        Row(Modifier.padding(start = 8.dp, top = 4.dp).height(IntrinsicSize.Min)) {
            Box(Modifier.width(1.dp).fillMaxHeight().background(palette.line))
            Column(Modifier.weight(1f).padding(start = 14.dp), Arrangement.spacedBy(10.dp), content = content)
        }
    }
}

/** Tool calls and thoughts as one line, so that code stays out of sight until asked for. */
@Composable
private fun ActivityView(items: List<Item>) {
    val isRunning = items.any { (it.content as? ItemContent.ToolCall)?.data?.status == ToolStatus.Running }
    Fold(summary(items), Icons.tools, WorkStatus.Running.takeIf { isRunning }) {
        for (item in items) when (val content = item.content) {
            is ItemContent.ToolCall -> ToolCallView(content.data)
            is ItemContent.Thought -> MarkdownView(content.data.text, palette.muted)
            is ItemContent.Other -> BlocksView(listOf(Block.Other(content.data)))
            else -> Unit
        }
    }
}

@Composable
private fun ToolCallView(call: ToolCall) {
    val hasFailed = call.status == ToolStatus.Failed
    if (call.content.isEmpty()) Small(call.title, color = if (hasFailed) palette.red else palette.muted, maxLines = 3)
    else Fold(call.title, Icons.tools, WorkStatus.Failed.takeIf { hasFailed }) { BlocksView(call.content) }
}

/** Extra content from an agent or a tool. */
@Composable
private fun BlocksView(blocks: List<Block>) {
    for (block in blocks) when (block) {
        is Block.Text -> CodeView(block.data.text)
        is Block.Image -> Picture(block.data)
        is Block.Link -> WebLink(block.data.name, block.data.uri)
        is Block.Diff -> Fold(block.data.path, Icons.pullRequest) {
            block.data.oldText?.let {
                Small("Before")
                CodeView(it)
                Small("After")
            }
            CodeView(block.data.newText)
        }
        is Block.Other -> Fold(block.data.kind, Icons.tools) { CodeView(block.data.json) }
    }
}

@Composable
private fun Picture(block: ImageBlock) {
    val picture by produceState<Result<ImageBitmap>?>(null, block) {
        value = withContext(Dispatchers.Default) { runCatching { decode(block.data) } }
    }
    val image = picture?.getOrNull()
    if (image != null) Image(image, "A picture from the agent", Modifier.fillMaxWidth().heightIn(max = 400.dp))
    else if (picture != null) Small("An image that cannot be shown")
}

/** Smaller when it is large, because a screenshot can take more memory than the app gets. */
private fun decode(data: String): ImageBitmap {
    val bytes = Base64.getMimeDecoder().decode(data)
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    options.inJustDecodeBounds = false
    options.inSampleSize = (maxOf(options.outWidth, options.outHeight) / 2000).coerceAtLeast(1)
    return requireNotNull(BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)).asImageBitmap()
}

@Composable
private fun UserMessageView(item: Item, message: UserMessage) = MessageColumn {
    val here = place
    if (message.sender == Sender.Skipper) Small("From Skipper")
    Files(message.attachments)
    if (message.text.isNotEmpty()) Bubble(message.text)
    if (message.delivery == Delivery.Waiting) {
        val agentId = here.overview.chats[item.chatId]?.agentId
        val canChange = message.sender == Sender.User &&
            here.state.agents.firstOrNull { it.id == agentId }?.abilities?.editWaiting == true
        Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Small("Waiting for the agent to finish")
            if (canChange) LinkText("Remove") {
                here.model.perform(Command.RemoveMessage(RemoveMessage(item.id)))
            }
        }
    }
}

/** A message that is on its way to the server. */
@Composable
fun OutgoingView(message: OutgoingMessage) = MessageColumn {
    val session = place.session
    Files(message.attachments)
    if (message.text.isNotEmpty()) Bubble(message.text, palette.muted)
    val failure = message.failure
    if (failure == null) Small("Sending…") else {
        Small("Not sent. $failure", color = palette.red)
        Row(horizontalArrangement = Arrangement.spacedBy(18.dp)) {
            LinkText("Try again") {
                session.discard(message)
                session.sendMessage(message.chatId, message.text, message.attachments)
            }
            LinkText("Discard") { session.discard(message) }
        }
    }
}

@Composable
private fun MessageColumn(content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(6.dp), Alignment.End, content)

@Composable
private fun Bubble(text: String, color: androidx.compose.ui.graphics.Color = palette.text) = Box(
    Modifier.padding(start = 40.dp).widthIn(max = 520.dp)
        .background(palette.bubble, RoundedCornerShape(18.dp, 18.dp, 5.dp, 18.dp)).padding(16.dp, 11.dp),
) { SelectionContainer { Words(text, color = color) } }

@Composable
private fun Files(files: List<Attachment>) {
    for (file in files) Row(
        Modifier.border(1.dp, palette.line, RoundedCornerShape(12.dp)).padding(12.dp, 8.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        Icon(Icons.clip, null, Modifier.size(16.dp), palette.muted)
        Small(file.name, maxLines = 1)
    }
}

/** Where another agent took over, and what it was told. */
@Composable
private fun AgentSwitchView(change: AgentSwitch) {
    val state = place.state
    val title = "${state.agentName(change.to)} took over from ${state.agentName(change.from)}"
    if (change.brief.isEmpty()) Small(title) else Fold(title, Icons.people) { MarkdownView(change.brief) }
}

/** What the agent asked and what the user said. */
@Composable
private fun AnsweredView(request: Request, answer: Answer) {
    val question = when (val content = request.content) {
        is RequestContent.Permission -> content.data.title
        is RequestContent.Questions -> content.data.questions.joinToString(" ") { it.text }
        is RequestContent.Plan -> null
    }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(Icons.check, null, Modifier.size(18.dp), palette.muted)
        Column(Modifier.weight(1f)) {
            if (question != null) Small(question)
            Words(skipper.core.words(request, answer), size = 14.sp, weight = FontWeight.Medium)
        }
    }
}
