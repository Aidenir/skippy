package skipper.app.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Switch
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import skipper.app.Draft
import skipper.app.DraftFile
import skipper.core.ServerSession
import skipper.core.Status
import skipper.core.asSentence
import skipper.core.model
import skipper.core.summary
import skipper.core.with
import skipper.protocol.*

/** Where the user writes: the text, what goes with it, and how the agent should work. */
@Composable
fun Composer(chat: Chat, prompt: String, onSend: () -> Unit) {
    val here = place
    val model = here.model
    val draft = model.drafts[chat.id] ?: Draft()
    val abilities = here.state.agents.firstOrNull { it.id == chat.agentId }?.abilities
    val options = agentOptions(chat.agentId, chat.id)
    var showsChoices by rememberSaveable { mutableStateOf(false) }
    val pick = rememberFilePicker(chat.id)
    val field = remember { TextFieldState(draft.text) }
    Column(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 4.dp)) {
        Column(
            Modifier.fillMaxWidth().background(palette.card, RoundedCornerShape(24.dp))
                .border(1.dp, palette.strongLine, RoundedCornerShape(24.dp)),
        ) {
            CompletionList(chat.id, field, options)
            if (draft.files.isNotEmpty()) DraftFiles(chat.id, draft.files)
            Row(verticalAlignment = Alignment.Bottom) {
                if (abilities?.attachments == true) IconAction(Icons.clip, "Attach files", palette.muted, onClick = pick)
                Field(
                    draft.text, { text -> model.editDraft(chat.id) { it.copy(text = text) } }, prompt,
                    Modifier.weight(1f).padding(
                        start = if (abilities?.attachments == true) 0.dp else 18.dp, top = 13.dp, bottom = 13.dp),
                    maxLines = 6, boxed = false,
                    options = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences), state = field)
                if (here.overview.isWorking(chat.id) && abilities?.interrupt == true) {
                    RoundButton(Icons.stop, "Stop the agent", isMain = false) {
                        model.perform(Command.Interrupt(Interrupt(chat.id)))
                    }
                }
                val canSend = draft.canBeSent && here.state.status !is Status.Stopped
                RoundButton(Icons.send, "Send", isMain = true, enabled = canSend) {
                    model.send(chat.id)
                    onSend()
                }
            }
        }
        Row(
            Modifier.clip(RoundedCornerShape(10.dp)).clickable(onClickLabel = "Choose agent and model") { showsChoices = true }
                .heightIn(min = 44.dp).padding(horizontal = 10.dp),
            Arrangement.spacedBy(7.dp), Alignment.CenterVertically,
        ) {
            Dot(palette.agent(chat.agentId))
            val next = chat.nextAgentId?.takeIf { it != chat.agentId }
            val memory = chat.context?.takeIf { it.sizeTokens > 0u }
                ?.let { "memory ${Math.round(100.0 * it.usedTokens.toDouble() / it.sizeTokens.toDouble())}% full" }
            Small(
                listOfNotNull(
                    here.state.agentName(chat.agentId), next?.let { "then ${here.state.agentName(it)}" },
                    options.summary(chat.settings), if (chat.settings.planFirst) "plan first" else null, memory,
                ).joinToString(" · "), Modifier.weight(1f, fill = false), maxLines = 1)
            Icon(Icons.down, null, Modifier.size(14.dp), palette.muted)
        }
    }
    if (showsChoices) Sheet({ showsChoices = false }) {
        AgentSwitcher(chat)
        ModelChoices(chat.agentId, options, chat.settings, abilities?.planFirst == true) {
            model.perform(Command.EditChatSettings(EditChatSettings(chat.id, it)))
        }
    }
}

@Composable
private fun RoundButton(
    icon: ImageVector, label: String, isMain: Boolean, enabled: Boolean = true, onClick: () -> Unit,
) = Box(
    Modifier.size(48.dp).clip(CircleShape).clickable(enabled, label, Role.Button, onClick = onClick)
        .alpha(if (enabled) 1f else 0.4f),
    Alignment.Center,
) {
    Icon(
        icon, label, Modifier.background(if (isMain) palette.text else palette.bubble, CircleShape).padding(9.dp)
            .size(18.dp), if (isMain) palette.panel else palette.text)
}

@Composable
private fun DraftFiles(chatId: ChatId, files: List<DraftFile>) {
    val model = place.model
    Row(
        Modifier.horizontalScroll(rememberScrollState()).padding(start = 12.dp, end = 12.dp, top = 12.dp),
        Arrangement.spacedBy(8.dp),
    ) {
        for (file in files) Row(
            Modifier.border(1.dp, palette.line, RoundedCornerShape(12.dp)).padding(start = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val state = file.state
            Column {
                Small(file.attachment.name.take(30), color = palette.text, maxLines = 1)
                if (state is DraftFile.State.Uploading) Small("Uploading…")
                if (state is DraftFile.State.Failed) Small(state.reason.take(40), color = palette.red, maxLines = 1)
            }
            IconAction(Icons.cross, "Remove ${file.attachment.name}", palette.muted) {
                model.editDraft(chatId) { draft ->
                    draft.copy(files = draft.files.filter { it.attachment.id != file.attachment.id })
                }
            }
        }
    }
}

/** Returns what opens Android's own list of files, which also has the photos. */
@Composable
private fun rememberFilePicker(chatId: ChatId): () -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val model = place.model
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        scope.launch {
            for (uri in uris) when (val file = withContext(Dispatchers.IO) { read(context, uri) }) {
                is PickedFile.Read -> model.attach(chatId, file.name, file.type, file.data)
                is PickedFile.Unusable -> model.alert = file.reason
            }
        }
    }
    return { launcher.launch(arrayOf("*/*")) }
}

private sealed interface PickedFile {
    class Read(val name: String, val type: String, val data: ByteArray) : PickedFile
    class Unusable(val reason: String) : PickedFile
}

private fun read(context: Context, uri: Uri): PickedFile {
    val resolver = context.contentResolver
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    } ?: "File"
    return try {
        // Reads one byte too many at most, because a huge file would fill the memory.
        val data = resolver.openInputStream(uri)?.use { it.readAtMost(ServerSession.LARGEST_ATTACHMENT + 1) }
        when {
            data == null -> PickedFile.Unusable("“$name” could not be read.")
            data.size > ServerSession.LARGEST_ATTACHMENT -> PickedFile.Unusable("“$name” is larger than 20 MB.")
            else -> PickedFile.Read(name, resolver.getType(uri) ?: "application/octet-stream", data)
        }
    } catch (_: IOException) {
        PickedFile.Unusable("“$name” could not be read.")
    } catch (_: SecurityException) {
        PickedFile.Unusable("“$name” could not be read.")
    }
}

private fun InputStream.readAtMost(limit: Int): ByteArray {
    val data = ByteArrayOutputStream()
    val part = ByteArray(64 * 1024)
    while (data.size() < limit) {
        val count = read(part, 0, minOf(part.size, limit - data.size()))
        if (count < 0) break
        data.write(part, 0, count)
    }
    return data.toByteArray()
}

// Agents and models

private val noOptions = AgentOptions(emptyList(), emptyList())

@Composable
fun agentOptions(agentId: AgentId, chatId: ChatId? = null): AgentOptions {
    val here = place
    val isOnline = here.state.status == Status.Online
    val found by produceState(agentId to noOptions, agentId, chatId, isOnline) {
        if (!isOnline) return@produceState
        val outcome = here.session.ask(Query.AgentOptions(AgentOptionsQuery(agentId, chatId)))
        if (outcome is QueryOutcome.AgentOptions) value = agentId to outcome.data
    }
    // Until the answer is there, the old one is about another agent.
    return if (found.first == agentId) found.second else noOptions
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(onClose: () -> Unit, content: @Composable () -> Unit) = ModalBottomSheet(
    onClose, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded)),
    containerColor = palette.panel, contentColor = palette.text,
) {
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 16.dp)) {
        content()
    }
}

/** Hands the chat to another agent, which is told what happened so far. */
@Composable
private fun AgentSwitcher(chat: Chat) {
    val here = place
    if (here.state.agents.size < 2) return
    var interrupts by remember { mutableStateOf(false) }
    val isWorking = here.overview.isWorking(chat.id)
    GroupTitle("Agent")
    val chosen = chat.nextAgentId ?: chat.agentId
    for (agent in here.state.agents) {
        Option(agent.name, agent.id == chosen, palette.agent(agent.id)) {
            if (agent.id != chosen) {
                val stops = interrupts && isWorking && agent.id != chat.agentId
                here.model.perform(Command.SwitchAgent(SwitchAgent(chat.id, agent.id, stops)))
            }
        }
    }
    if (isWorking) {
        val name = here.state.agentName(chat.agentId)
        SwitchRow("Switch now", "Stops $name. Otherwise the other agent starts when $name is done.", interrupts) {
            interrupts = it
        }
    }
}

/** Chooses the model, the effort and fast mode. Empty when the agent offers no choice. */
@Composable
fun ModelChoices(
    agentId: AgentId, options: AgentOptions, settings: ChatSettings, canPlan: Boolean, choose: (ChatSettings) -> Unit,
) {
    val current = options.model(settings)
    if (options.models.isNotEmpty()) GroupTitle("Model")
    for (model in options.models) {
        Option(model.name, model.id == current?.id, note = model.description) { choose(settings.with(model)) }
    }
    if (current != null && current.effortLevels.isNotEmpty()) {
        GroupTitle("Effort")
        Row(
            Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 4.dp),
            Arrangement.spacedBy(8.dp),
        ) {
            for (effort in current.effortLevels) {
                Chip(effort.asSentence(), effort == (settings.effort ?: current.defaultEffort)) {
                    choose(settings.copy(effort = effort))
                }
            }
        }
    }
    if (current?.supportsFast == true) {
        // Said next to the switch, because the user pays for it.
        val cost = when (agentId) {
            "claude" -> "Billed separately, not from your plan"
            "codex" -> "Uses up your plan sooner"
            else -> "Costs more"
        }
        SwitchRow("Fast mode", cost, settings.fast == true) { choose(settings.copy(fast = it)) }
    }
    if (canPlan) {
        SwitchRow(
            "Plan first", "The agent shows a plan and waits for your yes before it changes anything.",
            settings.planFirst) { choose(settings.copy(planFirst = it)) }
    }
}

/** One of several, of which one is chosen. */
@Composable
fun Option(
    title: String, isChosen: Boolean, dot: androidx.compose.ui.graphics.Color? = null, note: String? = null,
    onClick: () -> Unit,
) = Row(
    Modifier.fillMaxWidth().selectable(isChosen, role = Role.RadioButton, onClick = onClick).heightIn(min = 52.dp)
        .padding(horizontal = 20.dp, vertical = 6.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    if (dot != null) Dot(dot)
    Column(Modifier.weight(1f)) {
        Words(title, weight = if (isChosen) FontWeight.SemiBold else FontWeight.Normal)
        if (!note.isNullOrEmpty()) Small(note, maxLines = 2)
    }
    if (isChosen) Icon(Icons.check, null, Modifier.size(20.dp), palette.text)
}

@Composable
fun SwitchRow(title: String, note: String?, isOn: Boolean, onChange: (Boolean) -> Unit) = Row(
    Modifier.fillMaxWidth().toggleable(isOn, role = Role.Switch, onValueChange = onChange)
        .padding(horizontal = 20.dp, vertical = 10.dp),
    Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f)) {
        Words(title)
        if (note != null) Small(note)
    }
    Switch(isOn, null)
}
