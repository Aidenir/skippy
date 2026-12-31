package skipper.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.app.Screen
import skipper.core.Attention
import skipper.core.checksSummary
import skipper.core.asSentence
import skipper.core.isOpen
import skipper.core.isReady
import skipper.core.name
import skipper.core.reasonsToWait
import skipper.core.summary
import skipper.protocol.*

/** Words that open something in the app, tall enough for a finger. */
@Composable
fun LinkText(text: String, color: Color = palette.blue, onClick: () -> Unit) = Box(
    Modifier.clickable(role = Role.Button, onClick = onClick).heightIn(min = 32.dp), Alignment.CenterStart,
) { Words(text, color = color, size = 14.sp, maxLines = 2) }

/** Words at the top of a page that do something with it. */
@Composable
fun PageAction(text: String, onClick: () -> Unit) = Box(
    Modifier.clickable(role = Role.Button, onClick = onClick).heightIn(min = 48.dp).padding(horizontal = 16.dp),
    Alignment.Center,
) { Words(text, color = palette.blue, size = 15.sp, maxLines = 1) }

/** Text that comes from a server, so only links to web pages open. */
@Composable
fun WebLink(text: String, url: String) {
    val handler = LocalUriHandler.current
    val model = place.model
    if (!url.startsWith("https://")) Small(text)
    else LinkText(text) {
        try {
            handler.openUri(url)
        } catch (_: IllegalArgumentException) {
            model.alert = "There is no app on this phone that can open it."
        }
    }
}

@Composable
private fun Question(text: String) = Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
    StatusIcon(Mark.NeedsYou, 22.dp)
    SelectionContainer { Words(text, weight = FontWeight.SemiBold) }
}

/** One thing that waits for the user, wherever it comes from. */
@Composable
fun AttentionCard(attention: Attention) {
    when (attention) {
        is Attention.Trust -> TrustCard(attention.repository)
        is Attention.Asked -> RequestCard(attention.request, showsPlace = true)
        is Attention.Decide -> DecisionCard(attention.decision)
        is Attention.Merge -> PullRequestCard(attention.pullRequest, showsTask = true)
        is Attention.Kept -> KeptCard(attention.worktree, attention.kept)
    }
}

/** Asks once whether agents may start in a repository. */
@Composable
fun TrustCard(repository: Repository) = Card {
    val model = place.model
    Question("May agents work in “${repository.name}”?")
    Small(
        "Its scripts and hooks can run on the server without asking. Say yes only if you trust what is in it. " +
            "Until you decide, no agent starts on this trip.")
    Words(repository.folder, color = palette.muted, size = 13.sp, mono = true)
    Buttons(listOf("Trust it", "Don’t trust it")) {
        model.perform(Command.TrustRepository(TrustRepository(repository.id, it == 0)))
    }
}

/** Something an agent asks, with the answers as buttons. */
@Composable
fun RequestCard(request: Request, showsPlace: Boolean = false) = Card {
    val here = place
    var isAnswering by remember(request.id) { mutableStateOf(false) }
    fun send(answer: Answer, message: String? = null) {
        isAnswering = true
        here.model.perform(Command.AnswerRequest(AnswerRequest(request.id, answer))) { isDone ->
            if (isDone && message != null) here.session.sendMessage(request.chatId, message)
            if (!isDone) isAnswering = false
        }
    }
    if (showsPlace) ChatLink(request.chatId)
    when (val content = request.content) {
        is RequestContent.Permission -> {
            val options = content.data.options
            Question(content.data.title)
            // Only a single yes stands out. A lasting one should be a deliberate choice.
            val main = options.indexOfFirst { it.kind == PermissionKind.AllowOnce }
            Buttons(options.map { it.label }, !isAnswering, main) {
                send(Answer.Permission(PermissionAnswer(options[it].id)))
            }
        }
        is RequestContent.Questions -> QuestionsForm(request.id, content.data.questions, !isAnswering) {
            send(Answer.Questions(QuestionsAnswer(it)))
        }
        is RequestContent.Plan -> PlanForm(request.id, content.data, !isAnswering) { isApproved, words ->
            // An agent only reads a note with a no. With a yes it goes as a message.
            send(
                Answer.Plan(PlanAnswer(isApproved, words.takeUnless { isApproved })), words.takeIf { isApproved })
        }
    }
}

@Composable
private fun ChatLink(chatId: ChatId) {
    val here = place
    val chat = here.overview.chats[chatId] ?: return
    val task = chat.taskId?.let { here.overview.tasks[it] }
    LinkText(task?.title ?: here.overview.name(chat)) { here.model.openChat(chatId) }
}

@Composable
private fun QuestionsForm(
    id: RequestId, questions: List<Question>, isEnabled: Boolean, answer: (List<QuestionAnswer>) -> Unit,
) {
    val chosen = remember(id) { mutableStateMapOf<String, Set<String>>() }
    val texts = remember(id) { mutableStateMapOf<String, String>() }
    for (question in questions) {
        Question(question.text)
        for (option in question.options) {
            val isChosen = option.id in chosen[question.id].orEmpty()
            Row(
                Modifier.fillMaxWidth().toggleable(isChosen, isEnabled, if (question.allowsSeveral) Role.Checkbox else Role.RadioButton) {
                    val others = if (question.allowsSeveral) chosen[question.id].orEmpty() else emptySet()
                    chosen[question.id] = if (isChosen) others - option.id else others + option.id
                }.heightIn(min = 48.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
            ) {
                val icon = if (isChosen) Icons.checkCircle else Icons.circle
                Icon(icon, null, Modifier.size(22.dp), if (isChosen) palette.blue else palette.muted)
                Column(Modifier.weight(1f)) {
                    Words(option.label)
                    option.description?.let { Small(it) }
                }
            }
        }
        if (question.allowsText) {
            Field(texts[question.id].orEmpty(), { texts[question.id] = it }, "Or answer in your own words", maxLines = 5)
        }
    }
    fun written(question: Question) = texts[question.id]?.trim()?.ifEmpty { null }
    val isComplete = questions.all { !chosen[it.id].isNullOrEmpty() || written(it) != null }
    MainButton("Answer", Modifier.fillMaxWidth(), isEnabled && isComplete) {
        answer(questions.map { question ->
            val options = question.options.map { it.id }.filter { it in chosen[question.id].orEmpty() }
            QuestionAnswer(question.id, options, written(question))
        })
    }
}

/** The plan an agent proposes before it changes anything. */
@Composable
private fun PlanForm(id: RequestId, plan: ProposedPlan, isEnabled: Boolean, answer: (Boolean, String?) -> Unit) {
    var note by rememberSaveable(id) { mutableStateOf("") }
    val words = note.trim().ifEmpty { null }
    Question("Is this plan all right?")
    MarkdownView(plan.text)
    Field(note, { note = it }, "Anything to add or change?", maxLines = 6)
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        MainButton("Go ahead", Modifier.weight(1f), isEnabled) { answer(true, words) }
        OtherButton("Change it", Modifier.weight(1f), isEnabled && words != null) { answer(false, words) }
    }
}

/** Something that Skipper leaves to the user. */
@Composable
private fun DecisionCard(decision: Decision) = Card {
    val here = place
    var isAnswering by remember(decision.id) { mutableStateOf(false) }
    val task = decision.taskId?.let { here.overview.tasks[it] }
    val project = decision.projectId?.let { here.overview.projects[it] }
    val pullRequest = decision.pullRequestId?.let { here.overview.pullRequests[it] }
    if (task != null) LinkText(task.title) { here.model.open(Screen.TaskScreen(task.id)) }
    else if (project != null) LinkText(project.name) { here.model.openChat(project.chatId) }
    Question(decision.text)
    if (pullRequest != null) WebLink("#${pullRequest.number} in ${pullRequest.repository.name}", pullRequest.url)
    decision.quote?.let { QuoteView(it) }
    val quotes = decision.quotes.orEmpty()
    for (quote in quotes) QuoteView(quote)
    // Beside quotes, it only repeats their links for older apps.
    if (quotes.isEmpty()) decision.details?.let { MarkdownView(it, palette.muted) }
    for ((index, option) in decision.options.withIndex()) {
        val answer = {
            isAnswering = true
            here.model.perform(Command.AnswerDecision(AnswerDecision(decision.id, option.id))) { isDone ->
                if (!isDone) isAnswering = false
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            // The first one is what Skipper suggests.
            if (index == 0) MainButton(option.label, Modifier.fillMaxWidth(), !isAnswering, answer)
            else OtherButton(option.label, Modifier.fillMaxWidth(), !isAnswering, answer)
            option.description?.let { Small(it) }
        }
    }
}

/** Someone else's words, kept apart from Skipper's own. */
@Composable
private fun QuoteView(quote: Quote) = Row(
    Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(12.dp),
) {
    Box(Modifier.width(2.dp).fillMaxHeight().background(palette.strongLine))
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Small("${quote.author} wrote")
        // Plain text, so that it cannot dress up as something else.
        SelectionContainer { Words(quote.text, size = 15.sp) }
        quote.url?.let { WebLink("Show it", it) }
    }
}

/** Finished work that is only on the server, so Skipper did not clean it up. */
@Composable
private fun KeptCard(worktree: Worktree, kept: KeptWorktree) = Card {
    val here = place
    val task = worktree.taskId?.let { here.overview.tasks[it] }
    Question("“${task?.title ?: worktree.branch}” is over, but not all of it was pushed")
    Small(kept.message)
    Words(worktree.folder, color = palette.muted, size = 13.sp, mono = true)
    Small("Skipper removes the folder by itself once everything in it is pushed.")
    if (task != null) {
        MainButton("Open the task", Modifier.fillMaxWidth()) { here.model.open(Screen.TaskScreen(task.id)) }
    }
    OtherButton("Check again", Modifier.fillMaxWidth()) {
        here.model.perform(Command.RemoveWorktree(RemoveWorktree(worktree.id)))
    }
    kept.snapshot?.let { snapshot ->
        OtherButton("Delete it anyway…", Modifier.fillMaxWidth()) {
            here.model.confirmDiscard(worktree, kept.message, snapshot)
        }
    }
}

/** A pull request, what keeps it from being merged, and the button that merges it. */
@Composable
fun PullRequestCard(pullRequest: PullRequest, showsTask: Boolean = false) = Card {
    val model = place.model
    val task = if (showsTask) pullRequest.taskId?.let { place.overview.tasks[it] } else null
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
        if (task != null) LinkText(task.title) { model.open(Screen.TaskScreen(task.id)) }
        if (task?.title != pullRequest.name) Words(pullRequest.name, weight = FontWeight.SemiBold)
        WebLink("#${pullRequest.number} in ${pullRequest.repository.name}", pullRequest.url)
        Words(pullRequest.summary.asSentence(), color = color(pullRequest), size = 15.sp, weight = FontWeight.Medium)
        pullRequest.problem?.let { Small(it) }
        for (reason in pullRequest.reasonsToWait.drop(1)) Small(reason.asSentence())
        if (pullRequest.isOpen) {
            pullRequest.fix?.let { fix ->
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (fix.state == FixState.Working) StatusIcon(Mark.Working, 14.dp)
                    Small(fix.summary, color = if (fix.state == FixState.NeedsYou) palette.blue else palette.muted)
                }
            }
            pullRequest.details?.checksSummary?.let { Small(it) }
        }
        (pullRequest.merge as? MergeProgress.Failed)?.let {
            Small("Not merged. ${it.data.message}", color = palette.red)
        }
    }
    if (pullRequest.details != null) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (pullRequest.isReady) MainButton("Merge", Modifier.weight(1f)) { model.confirmMerge(pullRequest) }
            OtherButton("Changes", Modifier.weight(1f)) { model.open(Screen.ChangesScreen(pullRequest.id)) }
        }
    }
}

@Composable
private fun color(pullRequest: PullRequest): Color {
    val details = pullRequest.details
    return when {
        pullRequest.isReady -> palette.green
        pullRequest.problem != null || details == null -> palette.muted
        details.state == PullRequestState.Merged -> palette.purple
        details.state == PullRequestState.Open &&
            (MergeBlocker.ChecksFailed in details.blockers || MergeBlocker.Conflicts in details.blockers) -> palette.red
        else -> palette.text
    }
}
