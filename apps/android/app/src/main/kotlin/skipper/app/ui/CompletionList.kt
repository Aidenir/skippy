package skipper.app.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import skipper.core.Completion
import skipper.core.commands
import skipper.core.completed
import skipper.protocol.*

private data class Match(val title: String, val note: String, val text: String)

/** What can take the place of the word that is being written, when it starts with @ or /. */
@Composable
fun CompletionList(chatId: ChatId, field: TextFieldState, options: AgentOptions) {
    val completion by remember(field) {
        derivedStateOf {
            field.selection.takeIf { it.collapsed }?.let { Completion.find(field.text, it.start) }
        }
    }
    val files = foundFiles(chatId, completion?.takeIf { it.kind == Completion.Kind.File }?.query)
    val current = completion ?: return
    val matches = when (current.kind) {
        Completion.Kind.Command -> options.commands(current.query).map {
            Match(listOfNotNull("/${it.name}", it.argumentHint).joinToString(" "), it.description, "/${it.name} ")
        }
        Completion.Kind.File -> files.map { Match(it.completed.drop(1).trim(), "", it.completed) }
    }
    if (matches.isEmpty()) return
    Column(Modifier.fillMaxWidth().heightIn(max = 240.dp).verticalScroll(rememberScrollState()).padding(top = 8.dp)) {
        for (match in matches) Column(
            Modifier.fillMaxWidth().clickable(role = Role.Button) { field.complete(current, match.text) }
                .heightIn(min = 48.dp).padding(horizontal = 18.dp, vertical = 6.dp),
            Arrangement.Center,
        ) {
            Words(match.title, size = 15.sp, maxLines = 2)
            if (match.note.isNotEmpty()) Small(match.note, maxLines = 1)
        }
    }
}

private fun TextFieldState.complete(completion: Completion, with: String) = edit {
    // More can have been typed since the list was drawn.
    if (completion.end > length) return@edit
    replace(completion.start, completion.end, with)
    selection = TextRange(completion.start + with.length)
}

/** Keeps the last answer until the next one is there, so that the list does not flicker. */
@Composable
private fun foundFiles(chatId: ChatId, query: String?): List<FoundFile> {
    val session = place.session
    val files by produceState(emptyList(), chatId, query) {
        if (query == null) {
            value = emptyList()
            return@produceState
        }
        // Waits for a pause in the typing.
        delay(120)
        val outcome = session.ask(Query.FindFiles(FindFilesQuery(chatId, query, 20u)))
        value = (outcome as? QueryOutcome.Files)?.data?.files.orEmpty()
    }
    return files
}
