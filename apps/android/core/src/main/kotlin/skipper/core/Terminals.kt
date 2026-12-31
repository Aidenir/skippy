package skipper.core

import skipper.protocol.*

data class TerminalSize(val columns: UShort, val rows: UShort) {
    constructor(columns: Int, rows: Int) : this(
        columns.coerceIn(1, UShort.MAX_VALUE.toInt()).toUShort(),
        rows.coerceIn(1, UShort.MAX_VALUE.toInt()).toUShort())

    companion object {
        /** For a terminal that is not on screen yet. */
        val standard = TerminalSize(80, 24)
    }
}

/**
 * Shows one terminal on one screen, and goes on after the connection was lost.
 *
 * Nothing is sent before the first [resize], because the server draws the screen for the size it
 * knows.
 */
class TerminalAttachment internal constructor(
    val terminalId: TerminalId,
    private val terminals: TerminalChannels,
    internal val show: (TerminalFrame.Output) -> Unit,
) {
    internal var size: TerminalSize? = null
    internal var isResizing = false
    /** Null while there is no connection. */
    internal var channel: UInt? = null
    /** How much output the screen has. */
    internal var position: ULong? = null
    internal var hasEnded = false

    /** Tells the server how much fits on the screen. */
    fun resize(size: TerminalSize) {
        if (size == this.size) return
        this.size = size
        if (channel == null) terminals.start(this) else terminals.sendSize(this)
    }

    /** Sends what the user typed. It is lost when there is no connection. */
    fun send(bytes: ByteArray) = terminals.send(bytes, this)

    /** Stops showing the terminal, which keeps running. */
    fun detach() = terminals.remove(this)
}

/** The attachments of a session, and the channels they have on its connection. */
internal class TerminalChannels(private val link: Link) {
    /** What the channels need from the session. */
    interface Link {
        val isOnline: Boolean
        fun terminal(id: TerminalId): Terminal?
        fun send(message: ClientMessage)
        fun send(frame: TerminalFrame)
        fun enqueue(command: Command, finish: (CommandOutcome) -> Unit)
    }

    private val attachments = mutableListOf<TerminalAttachment>()
    private var last = 0u

    fun attach(terminalId: TerminalId, show: (TerminalFrame.Output) -> Unit) =
        TerminalAttachment(terminalId, this, show).also { attachments += it }

    /** Attaches every terminal on screen again. */
    fun connected() = attachments.toList().forEach(::start)

    fun disconnected() = attachments.forEach { it.channel = null }

    fun show(frame: TerminalFrame.Output) {
        val attachment = attachments.firstOrNull { it.channel == frame.channel } ?: return
        attachment.position = frame.position + frame.bytes.size.toULong()
        attachment.show(frame)
    }

    fun detached(channel: UInt) {
        val attachment = attachments.firstOrNull { it.channel == channel } ?: return
        attachment.channel = null
        attachment.hasEnded = true
    }

    fun start(attachment: TerminalAttachment) {
        if (!link.isOnline || attachment.channel != null || attachment.hasEnded || attachment.size == null) return
        // The size goes first, because a redraw is made for the size at that moment.
        sendSize(attachment)
        val channel = ++last
        attachment.channel = channel
        link.send(ClientMessage.AttachTerminal(AttachTerminal(attachment.terminalId, channel, attachment.position)))
    }

    /** Sends one size at a time, so that a keyboard that slides in does not flood the server. */
    fun sendSize(attachment: TerminalAttachment) {
        val size = attachment.size ?: return
        val terminal = link.terminal(attachment.terminalId) ?: return
        if (attachment.isResizing || attachment.hasEnded || !terminal.isRunning || terminal.size == size) return
        attachment.isResizing = true
        link.enqueue(Command.ResizeTerminal(ResizeTerminal(terminal.id, size.columns, size.rows))) { outcome ->
            attachment.isResizing = false
            // It changed again meanwhile.
            if (outcome is CommandOutcome.Done && attachment.size != size) sendSize(attachment)
        }
    }

    fun send(bytes: ByteArray, attachment: TerminalAttachment) {
        val channel = attachment.channel ?: return
        // Another device can have given the terminal its own size. The one in use decides.
        sendSize(attachment)
        link.send(TerminalFrame.Input(channel, bytes))
    }

    fun remove(attachment: TerminalAttachment) {
        attachments -= attachment
        val channel = attachment.channel ?: return
        attachment.channel = null
        link.send(ClientMessage.DetachTerminal(DetachTerminal(channel)))
    }
}

val Terminal.size get() = TerminalSize(columns, rows)
val Terminal.isRunning get() = state is TerminalState.Running

/** The shell ended without an error, so there is nothing left to read. */
val Terminal.endedWell get() = (state as? TerminalState.Exited)?.data?.code == 0

val Terminal.name get() = title.ifEmpty { folder.split('/').lastOrNull { it.isNotEmpty() } ?: "Terminal" }

/** Why nothing can be typed any more. Null while the shell runs. */
val Terminal.ending: String? get() = when (val state = state) {
    is TerminalState.Running -> null
    is TerminalState.Exited -> state.data.code?.let { "The shell ended with code $it." } ?: "The shell was stopped."
    is TerminalState.Lost -> "The shell stopped, because the server’s computer restarted or ended it."
    is TerminalState.Closed -> "The terminal was closed."
}

/** Where a new terminal beside a chat starts. */
fun Overview.terminalPlace(chat: Chat): TerminalPlace {
    val projectId = chat.projectId ?: return TerminalPlace.Folder(chat.folder)
    val taskId = chat.taskId
    if (taskId == null) {
        return if (projects[projectId]?.chatId == chat.id) TerminalPlace.Project(projectId)
        else TerminalPlace.Folder(chat.folder)
    }
    // With several, nobody knows which one is meant. The task's own folder holds them all.
    val usable = worktrees.values.filter {
        it.taskId == taskId && (it.state is WorktreeState.Ready || it.state is WorktreeState.Kept)
    }
    return usable.singleOrNull()?.let { TerminalPlace.Worktree(it.id) } ?: TerminalPlace.Folder(chat.folder)
}

/** The terminals that belong beside a chat, oldest first. */
fun Overview.terminals(chat: Chat): List<Terminal> = terminals.values.filter {
    when {
        chat.taskId != null -> it.taskId == chat.taskId
        chat.projectId != null -> it.projectId == chat.projectId && it.taskId == null
        else -> it.projectId == null && it.folder == chat.folder
    }
}.sortedWith(compareBy({ it.createdAt }, { it.id }))

/**
 * Whether these bytes are the emulator's answer to a program that asked about the terminal. The
 * server answers those itself, so a second answer would end up as typed text.
 */
fun isTerminalAnswer(bytes: ByteArray): Boolean = answer.matches(bytes.toString(Charsets.ISO_8859_1))

/** Where the cursor is, what the terminal is, its modes, its size, its colors and its settings. */
private val answer = Regex(
    "(?:\u001b\\[\\??\\d+;\\d+(?:;\\d+)?R" +
        "|\u001b\\[[?>=][\\d;]*c" +
        "|\u001b\\[\\??[\\d;]+n" +
        "|\u001b\\[\\??[\\d;]+\\\$y" +
        "|\u001b\\[\\?\\d+u" +
        "|\u001b\\[[\\d;]+t" +
        "|\u001b\\]\\d+;[^\u0007\u001b]*(?:\u0007|\u001b\\\\)" +
        "|\u001b[P_][^\u001b]*\u001b\\\\)+")
