package skipper.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.core.Status
import skipper.core.count
import skipper.core.name
import skipper.protocol.*

/** What a pull request changes, file by file. Only for reading. */
@Composable
fun ChangesPage(pullRequestId: PullRequestId) {
    val here = place
    val pullRequest = here.overview.pullRequests[pullRequestId]
    val changes = ChangesPlace.PullRequest(pullRequestId)
    val isOnline = here.state.status == Status.Online
    // A new commit changes the answer.
    val commit = pullRequest?.details?.commit
    val outcome by produceState<QueryOutcome?>(null, pullRequestId, commit, isOnline) {
        if (isOnline) value = here.session.ask(Query.ChangedFiles(ChangedFilesQuery(changes)))
    }
    Page(pullRequest?.name ?: "Changes", pullRequest?.let { "#${it.number} in ${it.repository.name}" }.orEmpty()) {
        when (val found = outcome) {
            null -> Note("Loading…")
            is QueryOutcome.Failed -> Note(found.data.message)
            is QueryOutcome.ChangedFiles -> LazyColumn(contentPadding = PaddingValues(bottom = 24.dp)) {
                item("count") {
                    val files = found.data.files
                    Small(
                        if (found.data.hasMore) "The first ${files.size} files"
                        else "${count(files.size, "file")} changed", Modifier.padding(20.dp, 12.dp))
                }
                items(found.data.files, { it.path }) { FileView(it, changes, commit) }
            }
            else -> Unit
        }
    }
}

@Composable
private fun FileView(file: ChangedFile, changes: ChangesPlace, commit: String?) {
    var isOpen by rememberSaveable { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().clickable { isOpen = !isOpen }.heightIn(min = 52.dp).padding(20.dp, 6.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        Icon(Icons.right, null, Modifier.size(16.dp).rotate(if (isOpen) 90f else 0f), palette.muted)
        Column(Modifier.weight(1f)) {
            Words(file.path.substringAfterLast('/'), size = 15.sp)
            val folder = file.path.substringBeforeLast('/', "")
            val kind = when (file.kind) {
                FileChangeKind.Added -> "New"
                FileChangeKind.Deleted -> "Deleted"
                FileChangeKind.Renamed -> "Was ${file.oldPath ?: "somewhere else"}"
                FileChangeKind.Modified -> null
            }
            val note = listOfNotNull(kind, folder.ifEmpty { null }).joinToString(" · ")
            if (note.isNotEmpty()) Small(note, maxLines = 2)
        }
        file.addedLines?.takeIf { it > 0u }?.let { Small("+$it", color = palette.green) }
        file.removedLines?.takeIf { it > 0u }?.let { Small("−$it", color = palette.red) }
    }
    if (isOpen) Lines(file, changes, commit)
}

@Composable
private fun Lines(file: ChangedFile, changes: ChangesPlace, commit: String?) {
    val session = place.session
    val outcome by produceState<QueryOutcome?>(null, file, commit) {
        value = session.ask(Query.FileChange(FileChangeQuery(changes, file.path)))
    }
    when (val found = outcome) {
        null -> Note("Loading…")
        is QueryOutcome.Failed -> Note(found.data.message)
        is QueryOutcome.FileChange -> when (val content = found.data.content) {
            FileChangeContent.Binary -> Note("Not a text file.")
            FileChangeContent.TooLarge -> Note("Too large to show here.")
            is FileChangeContent.Text -> HunksView(content.data.hunks)
        }
        else -> Unit
    }
}

/** More than this makes the app slow. */
private const val MOST_LINES = 1500

@Composable
private fun HunksView(hunks: List<Hunk>) {
    var left = MOST_LINES
    val shown = hunks.map { hunk ->
        val lines = hunk.lines.take(left)
        left -= lines.size
        hunk to lines
    }.filter { it.second.isNotEmpty() }
    Box(Modifier.fillMaxWidth().background(palette.code).horizontalScroll(rememberScrollState())) {
        // As wide as the longest line, so that the colors reach the end of every line.
        Column(Modifier.width(IntrinsicSize.Max).padding(vertical = 6.dp)) {
            for ((hunk, lines) in shown) {
                Small(
                    "Line ${hunk.newStart}" + (hunk.heading?.let { ", in $it" } ?: ""), Modifier.padding(16.dp, 6.dp),
                    maxLines = 1)
                for (line in lines) LineView(line)
            }
        }
    }
    if (shown.sumOf { it.second.size } < hunks.sumOf { it.lines.size }) Note("The rest is too long to show here.")
}

@Composable
private fun LineView(line: ChangedLine) {
    val (sign, color) = when (line.kind) {
        LineKind.Added -> "+" to palette.green
        LineKind.Removed -> "−" to palette.red
        LineKind.Unchanged -> " " to Color.Transparent
    }
    Text(
        "$sign ${line.text}", Modifier.fillMaxWidth().background(color.copy(alpha = color.alpha * 0.14f)).padding(horizontal = 16.dp),
        palette.text, fontSize = 13.sp, lineHeight = 20.sp, fontFamily = FontFamily.Monospace, softWrap = false)
}
