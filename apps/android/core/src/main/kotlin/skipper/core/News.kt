package skipper.core

import skipper.protocol.*

/** Something that happened while the user may be looking elsewhere. */
data class News(
    val kind: Kind,
    /** Missing when it is about something in Needs you that no chat has. */
    val chatId: ChatId?,
    /** The chat or project it is about. */
    val title: String,
    val text: String,
) {
    enum class Kind { Finished, NeedsYou, Failed }
}

/** What a change means to the user. Has to be asked before the change is applied. */
fun Overview.news(change: Change): News? = when (change) {
    is Change.Request -> {
        val request = change.data
        val chat = chats[request.chatId]
        if (request.state !is RequestState.Open || request.id in openRequests || chat == null || chat.archived) null
        else News(News.Kind.NeedsYou, chat.id, name(chat), when (val content = request.content) {
            is RequestContent.Permission -> content.data.title
            is RequestContent.Questions -> content.data.questions.firstOrNull()?.text ?: "The agent has a question"
            is RequestContent.Plan -> "The agent has a plan for you to read"
        })
    }
    is Change.Chat -> {
        val old = chats[change.data.id]
        if (change.data.archived || old == null || old.status == change.data.status ||
            change.data.status != ChatStatus.Failed) null
        else News(News.Kind.Failed, old.id, name(change.data), "The agent stopped and can’t go on by itself")
    }
    is Change.Turn -> {
        val turn = change.data
        val chat = chats[turn.chatId]
        // Tasks report to their project's chat, and what an agent starts by itself is not news.
        if (turn.end?.reason != TurnEndReason.Finished || turn.startedBy != TurnStart.Message ||
            turn.id !in runningTurns || chat == null || chat.archived || chat.taskId != null) null
        else News(News.Kind.Finished, chat.id, name(chat), "The agent is done")
    }
    is Change.Decision -> {
        val decision = change.data
        if (decision.state !is DecisionState.Open || decision.id in openDecisions) null
        else News(
            News.Kind.NeedsYou, null, decision.projectId?.let { projects[it]?.name } ?: "Skipper", decision.text)
    }
    is Change.PullRequest -> {
        val old = pullRequests[change.data.id]
        if (!change.data.isReady || old?.isReady == true) null
        else News(News.Kind.NeedsYou, null, change.data.name, "#${change.data.number} is ready to merge")
    }
    else -> null
}
