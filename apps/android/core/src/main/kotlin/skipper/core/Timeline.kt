package skipper.core

import skipper.protocol.*

/** The loaded part of a chat: its newest items, in order. */
data class Timeline(
    val items: List<Item>,
    val turns: Map<TurnId, Turn>,
    val requests: Map<RequestId, Request>,
    /** There are older items on the server. */
    val hasMore: Boolean,
    /** The server started over, so these items may have changed. A new page replaces them. */
    val isStale: Boolean = false,
) {
    constructor(page: ChatItems) : this(
        page.items.sortedBy { it.position }, page.turns.associateBy { it.id },
        page.requests.associateBy { it.id }, page.hasMore)

    fun withOlder(page: ChatItems): Timeline {
        val known = items.map { it.id }.toSet()
        return copy(
            items = (page.items.filter { it.id !in known } + items).sortedBy { it.position },
            turns = turns + page.turns.associateBy { it.id },
            requests = requests + page.requests.associateBy { it.id },
            hasMore = page.hasMore)
    }

    fun with(turn: Turn) = copy(turns = turns + (turn.id to turn))

    fun with(request: Request) = copy(requests = requests + (request.id to request))

    fun with(item: Item): Timeline {
        val index = items.indexOfLast { it.id == item.id }
        val oldest = items.firstOrNull()
        return when {
            index >= 0 && items[index].position == item.position ->
                copy(items = items.toMutableList().also { it[index] = item })
            // It belongs to a part that is not loaded, and comes along when that part is.
            index < 0 && hasMore && oldest != null && item.position < oldest.position -> this
            else -> {
                val others = items.filter { it.id != item.id }
                val place = others.indexOfLast { it.position <= item.position } + 1
                copy(items = others.toMutableList().also { it.add(place, item) })
            }
        }
    }

    fun without(itemId: ItemId) = copy(items = items.filter { it.id != itemId })

    fun with(change: TextAppended): Timeline {
        val index = items.indexOfLast { it.id == change.itemId }
        if (index < 0) return this
        return copy(items = items.toMutableList().also { it[index] = it[index].appending(change.text) })
    }

    /** The main agent's current to-do list. */
    val plan: Plan? get() = items.lastOrNull { it.parentId == null && it.content is ItemContent.Plan }
        ?.let { (it.content as ItemContent.Plan).data }

    /** The items as rows. Plans are left out, because they show beside the chat. */
    val rows: List<TimelineRow> get() {
        val children = items.groupBy { it.parentId }
        val loaded = items.map { it.id }.toSet()
        val missing = items.mapNotNull { it.parentId }.distinct().filter { it !in loaded }
        // They started before everything that is loaded, so they come first.
        return missing.map { TimelineRow.EarlierSubagent(it, rows(it, children, emptyMap(), 1)) } +
            rows(null, children, extraRows(), 0)
    }

    /** Answers and early ends have no position of their own, so each follows an item. */
    private fun extraRows(): Map<ItemId, List<TimelineRow>> {
        val main = items.filter { it.parentId == null }
        val extra = mutableMapOf<ItemId, MutableList<TimelineRow>>()
        for (request in requests.values.sortedBy { it.createdAt }) {
            val answer = (request.state as? RequestState.Answered)?.data ?: continue
            val before = main.lastOrNull {
                (request.turnId == null || it.turnId == request.turnId) && it.createdAt <= request.createdAt
            } ?: continue
            extra.getOrPut(before.id) { mutableListOf() } += TimelineRow.Answered(request, answer)
        }
        for (turn in turns.values) {
            val end = turn.end ?: continue
            if (end.reason == TurnEndReason.Finished && end.message == null) continue
            val last = main.lastOrNull { it.turnId == turn.id } ?: continue
            extra.getOrPut(last.id) { mutableListOf() } += TimelineRow.Stopped(turn, end)
        }
        return extra
    }
}

private fun rows(
    parent: ItemId?, children: Map<ItemId?, List<Item>>, extra: Map<ItemId, List<TimelineRow>>, depth: Int,
): List<TimelineRow> {
    // Agents do not nest this deep. The limit only stops items that point at each other.
    if (depth >= 16) return emptyList()
    val rows = mutableListOf<TimelineRow>()
    var activity = mutableListOf<Item>()
    fun closeActivity() {
        if (activity.isNotEmpty()) rows += TimelineRow.Activity(activity)
        activity = mutableListOf()
    }
    for (item in children[parent].orEmpty()) {
        val row = when (val content = item.content) {
            is ItemContent.ToolCall, is ItemContent.Thought, is ItemContent.Other -> {
                activity += item
                null
            }
            is ItemContent.Plan -> null
            is ItemContent.AgentMessage -> TimelineRow.AgentMessage(item, content.data)
                .takeUnless { content.data.text.isEmpty() && content.data.attachments.isEmpty() }
            is ItemContent.UserMessage -> TimelineRow.UserMessage(item, content.data)
            is ItemContent.Shell -> TimelineRow.Shell(item, content.data)
            is ItemContent.Notice -> TimelineRow.Notice(item, content.data)
            is ItemContent.AgentSwitch -> TimelineRow.AgentSwitch(item, content.data)
            is ItemContent.StandingAnswer -> TimelineRow.StandingAnswer(item, content.data)
            is ItemContent.Subagent ->
                TimelineRow.Subagent(item, content.data, rows(item.id, children, emptyMap(), depth + 1))
        }
        if (row != null) {
            closeActivity()
            rows += row
        }
        extra[item.id]?.let {
            closeActivity()
            rows += it
        }
    }
    closeActivity()
    return rows
}

/** One line or block in the chat as the user sees it. */
sealed interface TimelineRow {
    val id: String

    data class UserMessage(val item: Item, val message: skipper.protocol.UserMessage) : TimelineRow {
        override val id get() = item.id
    }
    data class AgentMessage(val item: Item, val message: AgentText) : TimelineRow {
        override val id get() = item.id
    }
    /** Tool calls and thoughts in a row, folded into one line. */
    data class Activity(val items: List<Item>) : TimelineRow {
        override val id get() = items.first().id
    }
    data class Subagent(
        val item: Item, val subagent: skipper.protocol.Subagent, val rows: List<TimelineRow>,
    ) : TimelineRow {
        override val id get() = item.id
    }
    /** What a subagent did, when the item that started it is not loaded. */
    data class EarlierSubagent(override val id: ItemId, val rows: List<TimelineRow>) : TimelineRow
    data class Shell(val item: Item, val shell: BackgroundShell) : TimelineRow {
        override val id get() = item.id
    }
    data class Notice(val item: Item, val notice: skipper.protocol.Notice) : TimelineRow {
        override val id get() = item.id
    }
    /** The user's lasting answer, given or taken back. */
    data class StandingAnswer(val item: Item, val note: StandingAnswerNote) : TimelineRow {
        override val id get() = item.id
    }
    data class AgentSwitch(val item: Item, val change: skipper.protocol.AgentSwitch) : TimelineRow {
        override val id get() = item.id
    }
    data class Answered(val request: Request, val answer: Answer) : TimelineRow {
        override val id get() = request.id
    }
    /** A turn that stopped before it was done. */
    data class Stopped(val turn: Turn, val end: TurnEnd) : TimelineRow {
        override val id get() = turn.id
    }
}

internal fun Item.appending(more: String): Item = when (val content = content) {
    is ItemContent.AgentMessage ->
        copy(content = ItemContent.AgentMessage(content.data.copy(text = content.data.text + more)))
    is ItemContent.Thought -> copy(content = ItemContent.Thought(content.data.copy(text = content.data.text + more)))
    is ItemContent.Shell -> copy(content = ItemContent.Shell(content.data.copy(output = content.data.output + more)))
    else -> this
}

/** Sums up what an agent did, such as "Read 3 files, ran 1 command". */
fun summary(activity: List<Item>): String {
    val calls = activity.mapNotNull { (it.content as? ItemContent.ToolCall)?.data }
    // A running call is what the user wants to know about.
    calls.firstOrNull { it.status == ToolStatus.Running }?.let { return it.title }
    if (calls.isEmpty()) {
        return if (activity.any { it.content is ItemContent.Other }) "Other output" else "Thought about it"
    }
    return calls.groupingBy { it.kind }.eachCount().entries
        .joinToString(", ") { (kind, count) -> phrase(kind, count) }.asSentence()
}

private fun phrase(kind: ToolKind, number: Int): String = when (kind) {
    ToolKind.Read -> "read ${count(number, "file")}"
    ToolKind.Edit -> "edited ${count(number, "file")}"
    ToolKind.Delete -> "deleted ${count(number, "file")}"
    ToolKind.Move -> "moved ${count(number, "file")}"
    ToolKind.Search -> "searched ${count(number, "time")}"
    ToolKind.Execute -> "ran ${count(number, "command")}"
    ToolKind.Think -> "thought"
    ToolKind.Fetch -> "opened ${count(number, "page")}"
    ToolKind.SwitchMode -> "changed mode"
    ToolKind.Other -> "used ${count(number, "tool")}"
}
