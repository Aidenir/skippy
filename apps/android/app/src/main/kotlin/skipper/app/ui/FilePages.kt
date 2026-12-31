package skipper.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import skipper.app.Screen
import skipper.core.OpenFile
import skipper.core.Status
import skipper.core.name
import skipper.protocol.*

/** Changes whenever an agent can have changed a file, or the server is back. */
@Composable
private fun moment(chatId: ChatId): Any =
    place.state.let { Pair(it.overview.chats[chatId]?.status, it.status == Status.Online) }

/** What is in one folder of a chat. */
@Composable
fun FolderPage(chatId: ChatId, path: String) {
    val here = place
    val chat = here.overview.chats[chatId]
    val outcome by produceState<QueryOutcome?>(null, chatId, path, moment(chatId)) {
        if (here.state.status != Status.Online) return@produceState
        value = here.session.ask(Query.ListFolder(ListFolderQuery(FilesPlace.Chat(chatId), path)))
    }
    Page(path.substringAfterLast('/').ifEmpty { "Files" }, path.ifEmpty { chat?.let(here.overview::name).orEmpty() }) {
        when (val found = outcome) {
            null -> Note("Loading…")
            is QueryOutcome.Failed -> Note(found.data.message)
            is QueryOutcome.Folder -> LazyColumn(contentPadding = PaddingValues(bottom = 24.dp)) {
                if (found.data.entries.isEmpty()) item { Note("Nothing in here") }
                items(found.data.entries, { it.name }) { entry ->
                    val full = if (path.isEmpty()) entry.name else "$path/${entry.name}"
                    val edited = here.model.files[here.model.fileKey(chatId, full)]?.state?.collectAsState()
                    val isEdited = edited?.value?.isEdited == true
                    ListRow(
                        entry.name, if (isEdited) "Not saved yet" else null, hasMarkColumn = false,
                        end = { if (entry.isFolder) Icon(Icons.right, "Folder", Modifier.size(18.dp), palette.muted) },
                    ) { here.model.open(if (entry.isFolder) Screen.Folder(chatId, full) else Screen.File(chatId, full)) }
                }
                if (found.data.hasMore) item { Note("There are more files than fit here.") }
            }
            else -> Unit
        }
    }
}

/** More than this makes writing slow on a phone. */
private const val MOST_TO_EDIT = 200_000

/** A file, to read and edit. */
@Composable
fun FilePage(chatId: ChatId, path: String) {
    val here = place
    val model = here.model
    val file = remember { model.file(chatId, path) }
    val state by file.state.collectAsState()
    var isEditing by rememberSaveable { mutableStateOf(state.isEdited) }
    LaunchedEffect(moment(chatId)) { if (here.state.status == Status.Online) file.reload() }
    DisposableEffect(file) {
        val key = model.fileKey(chatId, path)
        onDispose { model.keepIfEdited(key, file) }
    }
    Page(path.substringAfterLast('/'), path.substringBeforeLast('/', ""), {
        if (state.status != OpenFile.Status.Text) return@Page
        if (isEditing) {
            PageAction(if (state.isSaving) "Saving…" else if (state.isEdited) "Save" else "Done") {
                // In the scope of the app, so that leaving the page does not stop it.
                if (state.isEdited) model.scope.launch { file.save() } else isEditing = false
            }
        } else if (state.text.length <= MOST_TO_EDIT) PageAction("Edit") { isEditing = true }
    }) {
        state.failure?.let { Small("Not saved. $it", Modifier.padding(20.dp, 10.dp), palette.red) }
        when (val status = state.status) {
            OpenFile.Status.Loading -> Note("Loading…")
            OpenFile.Status.Binary -> Note("This file is not text, so it cannot be shown here.")
            OpenFile.Status.TooLarge -> Note("This file is too large to show here.")
            is OpenFile.Status.Failed -> Note(status.reason)
            OpenFile.Status.Text -> {
                var showsTheirs by remember(state.conflict) { mutableStateOf(false) }
                state.conflict?.let { ConflictView(file, it, showsTheirs) { shows -> showsTheirs = shows } }
                val theirs = (state.conflict as? OpenFile.Conflict.Changed)?.theirs?.takeIf { showsTheirs }
                if (theirs != null) Reader(theirs.text)
                else if (isEditing) Editor(file, state) else Reader(state.text)
            }
        }
    }
}

@Composable
private fun ConflictView(file: OpenFile, conflict: OpenFile.Conflict, showsTheirs: Boolean, show: (Boolean) -> Unit) {
    val scope = place.model.scope
    Column(Modifier.fillMaxWidth().background(palette.card).padding(16.dp), Arrangement.spacedBy(12.dp)) {
        when (conflict) {
            is OpenFile.Conflict.Changed -> {
                Words("Not saved, because this file changed while you were editing it.", size = 15.sp)
                Choices(listOf("Yours", "On the server now"), if (showsTheirs) 1 else 0) { show(it == 1) }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    MainButton("Save mine", Modifier.weight(1f)) { scope.launch { file.keepMine() } }
                    OtherButton("Use theirs", Modifier.weight(1f)) { file.takeTheirs() }
                }
            }
            OpenFile.Conflict.Gone -> {
                Words("Not saved, because this file is not there any more.", size = 15.sp)
                MainButton("Create it again", Modifier.fillMaxWidth()) { scope.launch { file.keepMine() } }
            }
            OpenFile.Conflict.Unreadable ->
                Words("Not saved, because this file is now something that cannot be edited here.", size = 15.sp)
        }
    }
}

private val codeStyle @Composable get() = TextStyle(
    palette.text, 13.sp, lineHeight = 20.sp, fontFamily = FontFamily.Monospace)

/** Line by line, so that a long file opens at once. */
@Composable
private fun Reader(text: String) {
    val lines = remember(text) { text.lines() }
    SelectionContainer {
        LazyColumn(Modifier.fillMaxSize().background(palette.code), contentPadding = PaddingValues(16.dp, 12.dp)) {
            items(lines.size) { index ->
                Text(lines[index], Modifier.fillMaxWidth(), style = codeStyle)
            }
        }
    }
}

@Composable
private fun ColumnScope.Editor(file: OpenFile, state: OpenFile.State) {
    val field = remember(file) { TextFieldState(state.text) }
    LaunchedEffect(field) { snapshotFlow { field.text.toString() }.collect(file::edit) }
    LaunchedEffect(state.generation) {
        // Someone else's version took the place of what was here.
        if (field.text.toString() != file.state.value.text) field.setTextAndPlaceCursorAtEnd(file.state.value.text)
    }
    BasicTextField(
        field, Modifier.weight(1f).fillMaxWidth().background(palette.code).padding(16.dp, 12.dp)
            .semantics { contentDescription = "Text of the file" },
        textStyle = codeStyle, cursorBrush = SolidColor(palette.text),
        keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false))
}
