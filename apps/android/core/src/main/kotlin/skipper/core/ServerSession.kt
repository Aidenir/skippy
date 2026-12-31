package skipper.core

import java.util.Base64
import java.util.UUID
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import skipper.protocol.*

sealed interface Status {
    data object Connecting : Status
    data object Online : Status
    /** Tries again by itself. */
    data class Offline(val reason: String) : Status
    /** Trying again would not help. */
    data class Stopped(val reason: String) : Status
}

/** A message the server has not confirmed yet. */
data class OutgoingMessage(
    val id: CommandId,
    val chatId: ChatId,
    val text: String,
    val attachments: List<Attachment>,
    /** Set when the server has saved it. It then shows up as an item. */
    val itemId: ItemId? = null,
    val failure: String? = null,
)

data class SessionState(
    val status: Status = Status.Connecting,
    val agents: List<Agent> = emptyList(),
    /** Missing until the first connection. */
    val serverVersion: String? = null,
    val overview: Overview = Overview(),
    val outgoing: List<OutgoingMessage> = emptyList(),
) {
    fun agentName(id: AgentId) = agents.firstOrNull { it.id == id }?.name ?: id

    /** The user's choice, or else the first agent the server has. */
    val defaultAgentId: AgentId? get() =
        (agents.firstOrNull { it.id == overview.settings.defaultAgentId } ?: agents.firstOrNull())?.id

    fun defaults(agentId: AgentId): ChatSettings =
        overview.settings.agentDefaults.firstOrNull { it.agentId == agentId }?.settings
            ?: ChatSettings(planFirst = false)
}

data class ChatView(val timeline: Timeline? = null, val isLoading: Boolean = false, val failure: String? = null)

/**
 * Stays connected to one server and keeps up with it. Everything runs in [scope], which has to use
 * a single thread. All functions have to be called on that thread too.
 */
class ServerSession(
    val server: SavedServer,
    private val key: DeviceKey,
    private val scope: CoroutineScope,
    private val connect: Connect,
) {
    private val mutableState = MutableStateFlow(SessionState())
    val state: StateFlow<SessionState> = mutableState.asStateFlow()

    /** What happens while connected, and not what was missed while offline. */
    private val mutableNews = MutableSharedFlow<News>(extraBufferCapacity = 64)
    val news: SharedFlow<News> = mutableNews.asSharedFlow()

    private class PendingCommand(val call: CommandCall, val finish: (CommandOutcome) -> Unit)

    private var job: Job? = null
    private var transport: Transport? = null
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var cursor: Cursor? = null
    private val chats = mutableMapOf<ChatId, MutableStateFlow<ChatView>>()
    private val openChats = mutableSetOf<ChatId>()
    private val commands = mutableListOf<PendingCommand>()
    private val pages = mutableMapOf<QueryId, ChatItemsQuery>()
    private val questions = mutableMapOf<QueryId, CompletableDeferred<QueryOutcome>>()
    private val terminals = TerminalChannels(object : TerminalChannels.Link {
        override val isOnline get() = state.value.status == Status.Online
        override fun terminal(id: TerminalId) = state.value.overview.terminals[id]
        override fun send(message: ClientMessage) {
            transport?.send(message)
        }
        override fun send(frame: TerminalFrame) {
            transport?.send(frame.encoded())
        }
        override fun enqueue(command: Command, finish: (CommandOutcome) -> Unit) =
            enqueue(CommandCall(newId(), command), finish)
    })

    // Connection

    fun start() {
        if (job == null) job = scope.launch { run() }
    }

    /**
     * Disconnects until the next [start]. Commands without an answer wait for it. The server may
     * have done them already, and only recognizes them by the ids they have now.
     */
    fun stop() {
        job?.cancel()
        job = null
        transport?.close()
        mutableState.update { it.copy(status = Status.Connecting) }
    }

    /** Disconnects for good. */
    fun end() {
        stop()
        failCommands(NOT_CONNECTED)
    }

    /** Skips the wait before the next attempt, for example when the phone has a network again. */
    fun retryNow() {
        wake.trySend(Unit)
    }

    /** Starts over, for example because the phone moved to another network. */
    fun reconnect() {
        transport?.close()
        retryNow()
    }

    private suspend fun run() {
        var delay = SHORTEST_DELAY
        while (true) {
            try {
                stayConnected()
            } catch (error: Exception) {
                if (error is CancellationException && error !is TimeoutCancellationException) throw error
                // A connection that worked starts over with the shortest wait.
                if (state.value.status == Status.Online) delay = SHORTEST_DELAY
                if (isFinal(error)) {
                    mutableState.update { it.copy(status = Status.Stopped(describe(error))) }
                    failCommands(describe(error))
                    return
                }
                mutableState.update { it.copy(status = Status.Offline(describe(error))) }
            }
            val woken = withTimeoutOrNull(delay) { wake.receive() } != null
            delay = if (woken) SHORTEST_DELAY else (delay * 2).coerceAtMost(LONGEST_DELAY)
        }
    }

    private fun isFinal(error: Exception) = when (error) {
        is TransportError.BadAddress, is TransportError.WrongServer, is ConnectError.ServerTooOld,
        is ConnectError.ServerTooNew -> true
        is ConnectError.Refused -> error.reason != RefusedReason.BadMessage
        else -> false
    }

    private suspend fun stayConnected() {
        val transport = connect(server.address, server.fingerprint)
        try {
            val welcome = transport.connect(server, key)
            mutableState.update { it.copy(agents = welcome.agents, serverVersion = welcome.serverVersion) }
            this.transport = transport
            transport.send(ClientMessage.Subscribe(Subscribe(cursor)))
            // The server ignores the ones it already did, because they keep their ids.
            for (command in commands) transport.send(ClientMessage.Command(command.call))
            while (true) {
                when (val next = transport.receive()) {
                    is Incoming.Text -> handle(next.message())
                    is Incoming.Bytes -> (TerminalFrame.parse(next.bytes) as? TerminalFrame.Output)?.let(terminals::show)
                }
            }
        } finally {
            transport.close()
            disconnected()
        }
    }

    private fun disconnected() {
        transport = null
        terminals.disconnected()
        pages.clear()
        val waiting = questions.values.toList()
        questions.clear()
        for (question in waiting) question.complete(QueryOutcome.Failed(failure(NOT_CONNECTED)))
        for (chat in chats.values) chat.update { it.copy(isLoading = false) }
    }

    private fun handle(message: ServerMessage) {
        when (message) {
            is ServerMessage.Snapshot -> {
                cursor = message.data.cursor
                mutableState.update { it.copy(overview = Overview(message.data)) }
                for (chat in chats.values) chat.update { it.copy(timeline = it.timeline?.copy(isStale = true)) }
            }
            is ServerMessage.Event -> apply(message.data)
            is ServerMessage.CaughtUp -> {
                mutableState.update { it.copy(status = Status.Online) }
                for (chatId in openChats) loadIfNeeded(chatId)
                terminals.connected()
            }
            is ServerMessage.CommandResult -> {
                val index = commands.indexOfFirst { it.call.id == message.data.id }
                if (index >= 0) commands.removeAt(index).finish(message.data.outcome)
            }
            is ServerMessage.QueryResult -> finish(message.data)
            is ServerMessage.Refused -> throw ConnectError.Refused(message.data.reason)
            is ServerMessage.TerminalDetached -> terminals.detached(message.data.channel)
            is ServerMessage.Hello, is ServerMessage.Paired, is ServerMessage.Welcome ->
                throw ConnectError.Unexpected()
        }
    }

    // Changes from the server

    private fun apply(event: Event) {
        val last = cursor ?: return
        if (event.seq <= last.seq) return
        cursor = last.copy(seq = event.seq)
        val before = state.value
        val news = if (before.status == Status.Online) before.overview.news(event.change) else null
        val overview = before.overview.applying(event.change)
        if (overview !== before.overview) mutableState.update { it.copy(overview = overview) }
        if (news != null) mutableNews.tryEmit(news)
        when (val change = event.change) {
            is Change.Turn -> edit(change.data.chatId) { it.with(change.data) }
            is Change.Request -> edit(change.data.chatId) { it.with(change.data) }
            is Change.Item -> {
                edit(change.data.chatId) { it.with(change.data) }
                forgetOutgoing { it.itemId == change.data.id }
            }
            is Change.ItemRemoved -> edit(change.data.chatId) { it.without(change.data.itemId) }
            is Change.TextAppended -> edit(change.data.chatId) { it.with(change.data) }
            else -> Unit
        }
    }

    private fun edit(chatId: ChatId, change: (Timeline) -> Timeline) {
        chats[chatId]?.update { view -> view.copy(timeline = view.timeline?.let(change)) }
    }

    private fun forgetOutgoing(which: (OutgoingMessage) -> Boolean) {
        if (state.value.outgoing.any(which)) {
            mutableState.update { state -> state.copy(outgoing = state.outgoing.filterNot(which)) }
        }
    }

    // Chats

    private fun holder(chatId: ChatId) = chats.getOrPut(chatId) { MutableStateFlow(ChatView()) }

    fun chat(chatId: ChatId): StateFlow<ChatView> = holder(chatId).asStateFlow()

    /** Loads a chat, and keeps it loaded. */
    fun open(chatId: ChatId) {
        openChats += chatId
        if (state.value.status == Status.Online) loadIfNeeded(chatId)
    }

    fun loadOlder(chatId: ChatId) {
        val timeline = holder(chatId).value.timeline ?: return
        if (timeline.hasMore) timeline.items.firstOrNull()?.let { load(chatId, it.position) }
    }

    private fun loadIfNeeded(chatId: ChatId) {
        if (holder(chatId).value.timeline?.isStale != false) load(chatId, null)
    }

    private fun load(chatId: ChatId, before: ULong?) {
        val holder = holder(chatId)
        val transport = transport ?: return
        if (holder.value.isLoading) return
        holder.update { it.copy(isLoading = true, failure = null) }
        val query = ChatItemsQuery(chatId, before, PAGE_SIZE)
        val id = newId()
        pages[id] = query
        transport.send(ClientMessage.Query(QueryCall(id, Query.ChatItems(query))))
    }

    private fun finish(result: QueryResult) {
        questions.remove(result.id)?.let {
            it.complete(result.outcome)
            return
        }
        val query = pages.remove(result.id) ?: return
        val holder = holder(query.chatId)
        when (val outcome = result.outcome) {
            is QueryOutcome.ChatItems -> {
                val page = outcome.data
                holder.update {
                    val timeline = if (query.before == null) Timeline(page) else it.timeline?.withOlder(page)
                    it.copy(timeline = timeline, isLoading = false)
                }
                val loaded = page.items.map { it.id }.toSet()
                forgetOutgoing { it.itemId in loaded }
            }
            is QueryOutcome.Failed -> holder.update { it.copy(isLoading = false, failure = outcome.data.message) }
            else -> holder.update { it.copy(isLoading = false) }
        }
    }

    // Questions

    /** Asks the server something, and waits for the answer. */
    suspend fun ask(query: Query): QueryOutcome {
        val transport = transport ?: return QueryOutcome.Failed(failure(NOT_CONNECTED))
        val id = newId()
        val answer = CompletableDeferred<QueryOutcome>()
        questions[id] = answer
        try {
            transport.send(ClientMessage.Query(QueryCall(id, query)))
            return answer.await()
        } finally {
            questions.remove(id)
        }
    }

    // Terminals

    /** Shows a terminal's output until it is detached. */
    fun attach(terminalId: TerminalId, show: (TerminalFrame.Output) -> Unit): TerminalAttachment =
        terminals.attach(terminalId, show)

    // Commands

    /** Sends a command, again after a reconnect if needed, and waits for its result. */
    suspend fun perform(command: Command): CommandOutcome {
        val result = CompletableDeferred<CommandOutcome>()
        enqueue(CommandCall(newId(), command)) { result.complete(it) }
        return result.await()
    }

    /** Shows the message at once and marks it if it could not be sent. */
    fun sendMessage(chatId: ChatId, text: String, attachments: List<Attachment> = emptyList()) {
        val id = newId()
        mutableState.update { it.copy(outgoing = it.outgoing + OutgoingMessage(id, chatId, text, attachments)) }
        val command = Command.SendMessage(SendMessage(chatId, text, attachments.map { it.id }))
        enqueue(CommandCall(id, command)) { finishMessage(id, chatId, it) }
    }

    fun discard(message: OutgoingMessage) = forgetOutgoing { it.id == message.id }

    private fun finishMessage(id: CommandId, chatId: ChatId, outcome: CommandOutcome) {
        fun edit(change: (OutgoingMessage) -> OutgoingMessage) = mutableState.update { state ->
            state.copy(outgoing = state.outgoing.map { if (it.id == id) change(it) else it })
        }
        when (outcome) {
            is CommandOutcome.MessageSaved -> {
                val itemId = outcome.data.itemId
                val isShown = holder(chatId).value.timeline?.items.orEmpty().any { it.id == itemId }
                if (isShown) forgetOutgoing { it.id == id } else edit { it.copy(itemId = itemId) }
            }
            is CommandOutcome.Failed -> edit { it.copy(failure = outcome.data.message) }
            else -> forgetOutgoing { it.id == id }
        }
    }

    private fun enqueue(call: CommandCall, finish: (CommandOutcome) -> Unit) {
        (state.value.status as? Status.Stopped)?.let {
            finish(CommandOutcome.Failed(failure(it.reason)))
            return
        }
        commands += PendingCommand(call, finish)
        transport?.send(ClientMessage.Command(call))
    }

    private fun failCommands(reason: String) {
        val waiting = commands.toList()
        commands.clear()
        for (command in waiting) command.finish(CommandOutcome.Failed(failure(reason)))
    }

    /** Uploads a file in parts. Returns what went wrong, if anything. */
    suspend fun upload(data: ByteArray, attachment: Attachment): String? {
        var offset = 0
        do {
            val end = (offset + PART_SIZE).coerceAtMost(data.size)
            val part = Base64.getEncoder().encodeToString(data.copyOfRange(offset, end))
            val outcome = perform(Command.UploadAttachment(UploadAttachment(attachment, offset.toULong(), part)))
            if (outcome is CommandOutcome.Failed) return outcome.data.message
            offset = end
        } while (offset < data.size)
        return null
    }

    companion object {
        /** The most that the server takes for one file. */
        const val LARGEST_ATTACHMENT = 20 * 1024 * 1024
        private const val PART_SIZE = 1024 * 1024
        private const val PAGE_SIZE = 100u
        private const val SHORTEST_DELAY = 500L
        private const val LONGEST_DELAY = 30_000L
        private const val NOT_CONNECTED = "Not connected."

        fun newId() = UUID.randomUUID().toString()

        private fun failure(message: String) = Failure(FailureReason.WrongState, message)
    }
}
