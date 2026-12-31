package skipper.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import skipper.app.AppModel
import skipper.core.name
import skipper.core.summary
import skipper.protocol.*

private fun AppModel.takeBack(answer: StandingAnswer) =
    perform(Command.RemoveStandingAnswer(RemoveStandingAnswer(answer.id)))

/** Everything that holds in one place, each with a way to take it back. */
@Composable
fun StandingAnswerList(answers: List<StandingAnswer>) {
    val here = place
    if (answers.isEmpty()) return
    GroupTitle("What you allowed")
    for (answer in answers) Row(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp),
        Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Words(answer.summary)
            val detail = listOfNotNull(
                here.overview.name(answer.place)?.replaceFirstChar { it.uppercase() },
                answer.words?.let { "You wrote: “${it.text}”" })
            if (detail.isNotEmpty()) Small(detail.joinToString(". "), maxLines = 3)
        }
        LinkText("Take back") { here.model.takeBack(answer) }
    }
}

/** In the chat: what the user allowed or took back, with a way to undo it. */
@Composable
fun StandingAnswerNotice(note: StandingAnswerNote) {
    val here = place
    val what = listOfNotNull(note.answer.summary, here.overview.name(note.answer.place)).joinToString(", ")
    Column {
        Small(if (note.removed) "Taken back: $what" else what)
        if (!note.removed && note.answer.id in here.overview.standingAnswers) {
            LinkText("Undo") { here.model.takeBack(note.answer) }
        }
    }
}
