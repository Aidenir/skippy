package skipper.app

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import skipper.core.Connect
import skipper.core.OpenFile
import skipper.core.SavedServer
import skipper.core.ServerSession
import skipper.core.describe
import skipper.core.pair
import skipper.protocol.*

/** What the code and the server call a project is a trip to the user. */
enum class Tab(val title: String) {
    NeedsYou("Needs you"), Projects("Trips"), Chats("Chats"), Settings("Settings")
}

/** What is on screen above the tabs. */
sealed interface Screen {
    data class ChatScreen(val chatId: ChatId) : Screen
    data class TaskScreen(val taskId: TaskId) : Screen
    data class ChangesScreen(val pullRequestId: PullRequestId) : Screen
    /** Relative to the folder of the chat, which is itself the empty path. */
    data class Folder(val chatId: ChatId, val path: String) : Screen
    data class File(val chatId: ChatId, val path: String) : Screen
    data class Terminals(val chatId: ChatId) : Screen
    data class TerminalScreen(val terminalId: TerminalId) : Screen
    data class NewWork(val isProject: Boolean) : Screen
    data object PairServer : Screen
}

/** A question before something that cannot be undone. */
data class Confirmation(val title: String, val text: String, val button: String, val run: () -> Unit)

/** A file that goes with a message that is still being written. */
data class DraftFile(val attachment: Attachment, val state: State = State.Uploading) {
    sealed interface State {
        data object Uploading : State
        data object Ready : State
        data class Failed(val reason: String) : State
    }
}

data class Draft(val text: String = "", val files: List<DraftFile> = emptyList()) {
    /** Waits for the uploads, and for the user to deal with one that failed. */
    val canBeSent get() = (text.isNotBlank() || files.isNotEmpty()) && files.all { it.state == DraftFile.State.Ready }

    companion object {
        /** The server refuses a message with more. */
        const val MOST_FILES = 20
    }
}

/** The state of the app. All of it belongs to the main thread, where [scope] runs too. */
class AppModel(
    val scope: CoroutineScope,
    private val storage: Storage,
    private val keys: DeviceKeys,
    private val connect: Connect,
) {
    var saved by mutableStateOf(storage.load())
        private set
    var tab by mutableStateOf(Tab.NeedsYou)
    val screens = mutableStateListOf<Screen>()
    var alert by mutableStateOf<String?>(null)
    var confirmation by mutableStateOf<Confirmation?>(null)
    /** A pairing link from outside the app, until the user has decided about it. */
    var offeredLink by mutableStateOf<PairingLink?>(null)

    /** One for each server, also for those not on screen, because they can have news too. */
    var sessions by mutableStateOf<Map<String, ServerSession>>(emptyMap())
        private set

    val session: ServerSession? get() = sessions[saved.currentId] ?: sessions.values.firstOrNull()

    init {
        for (server in saved.servers) addSession(server)
    }

    fun edit(change: (Saved) -> Saved) {
        saved = change(saved)
        storage.save(saved)
    }

    private var isRunning = false

    fun start() {
        isRunning = true
        for (session in sessions.values) {
            session.start()
            session.retryNow()
        }
    }

    fun stop() {
        isRunning = false
        for (session in sessions.values) session.stop()
    }

    // Servers

    private fun addSession(server: SavedServer) {
        // Without its key, the phone has to be paired again.
        val key = keys.find(server.keyName) ?: return
        val session = ServerSession(server, key, scope, connect)
        sessions = sessions + (server.id to session)
        if (isRunning) session.start()
    }

    fun choose(server: SavedServer) {
        if (server.id == session?.server?.id) return
        edit { it.copy(currentId = server.id) }
        screens.clear()
    }

    var isPairing by mutableStateOf(false)
        private set

    /** Goes on when the screen turns, because the link only works once. */
    fun startPairing(link: PairingLink, deviceName: String) {
        if (isPairing) return
        isPairing = true
        scope.launch {
            try {
                alert = pair(link, deviceName)
            } finally {
                isPairing = false
            }
        }
    }

    /** Returns what went wrong, if anything. */
    suspend fun pair(link: PairingLink, deviceName: String): String? {
        val name = "server-${ServerSession.newId()}"
        val server = try {
            pair(link, deviceName, name, keys.make(name), connect)
        } catch (error: kotlinx.coroutines.TimeoutCancellationException) {
            keys.remove(name)
            return describe(error)
        } catch (error: kotlinx.coroutines.CancellationException) {
            keys.remove(name)
            throw error
        } catch (error: Exception) {
            keys.remove(name)
            return describe(error)
        }
        // Pairing again replaces the old one.
        saved.servers.filter { it.fingerprint == server.fingerprint }.forEach(::forget)
        edit { it.copy(servers = it.servers + server, currentId = server.id) }
        addSession(server)
        screens.clear()
        tab = Tab.NeedsYou
        return null
    }

    fun forget(server: SavedServer) {
        sessions[server.id]?.end()
        sessions = sessions - server.id
        keys.remove(server.keyName)
        edit { saved ->
            saved.copy(servers = saved.servers - server, currentId = saved.currentId.takeIf { it != server.id })
        }
        screens.clear()
    }

    // Screens

    fun open(screen: Screen) {
        if (screens.lastOrNull() != screen) screens += screen
    }

    fun back() {
        screens.removeLastOrNull()
    }

    /** Opens what a notification is about. */
    fun openFromOutside(serverId: String, chatId: ChatId?) {
        saved.servers.firstOrNull { it.id == serverId }?.let(::choose) ?: return
        screens.clear()
        tab = Tab.NeedsYou
        chatId?.let { openChat(it) }
    }

    /** A task's chat shows with the task. */
    fun openChat(chatId: ChatId) {
        val taskId = session?.state?.value?.overview?.chats?.get(chatId)?.taskId
        open(if (taskId != null) Screen.TaskScreen(taskId) else Screen.ChatScreen(chatId))
    }

    // Commands

    /** Shows what went wrong, if anything does, and tells [finished] whether it worked. */
    fun perform(command: Command, finished: (Boolean) -> Unit = {}) {
        val session = session ?: return
        scope.launch {
            val outcome = session.perform(command)
            if (outcome is CommandOutcome.Failed) alert = outcome.data.message
            finished(outcome !is CommandOutcome.Failed)
        }
    }

    // Messages that are not sent yet

    /** Stays while the user looks at something else. */
    val drafts = mutableStateMapOf<ChatId, Draft>()

    fun editDraft(chatId: ChatId, change: (Draft) -> Draft) {
        drafts[chatId] = change(drafts[chatId] ?: Draft())
    }

    /** Uploads at once, so that sending the message later is quick. */
    fun attach(chatId: ChatId, name: String, mimeType: String, data: ByteArray) {
        val session = session ?: return
        if ((drafts[chatId]?.files?.size ?: 0) >= Draft.MOST_FILES) {
            alert = "One message can take ${Draft.MOST_FILES} files."
            return
        }
        val file = Attachment(ServerSession.newId(), name, mimeType, data.size.toULong())
        editDraft(chatId) { it.copy(files = it.files + DraftFile(file)) }
        scope.launch {
            val failure = session.upload(data, file)
            val state = failure?.let { DraftFile.State.Failed(it) } ?: DraftFile.State.Ready
            // It can be removed again, or the whole message sent, by now.
            if (drafts[chatId]?.files.orEmpty().any { it.attachment.id == file.id }) {
                editDraft(chatId) { draft ->
                    draft.copy(files = draft.files.map { if (it.attachment.id == file.id) it.copy(state = state) else it })
                }
            }
        }
    }

    fun send(chatId: ChatId) {
        val draft = drafts[chatId]?.takeIf { it.canBeSent } ?: return
        session?.sendMessage(chatId, draft.text.trim(), draft.files.map { it.attachment })
        drafts.remove(chatId)
    }

    // Files

    /** Those with changes that are not saved, which stay while the user looks at something else. */
    val files = mutableStateMapOf<String, OpenFile>()

    fun fileKey(chatId: ChatId, path: String) = "${session?.server?.id}/$chatId/$path"

    fun file(chatId: ChatId, path: String): OpenFile =
        files[fileKey(chatId, path)] ?: OpenFile(FilesPlace.Chat(chatId), path, session ?: error("No server"))

    /** The key has to be from before, because another server can be on screen by now. */
    fun keepIfEdited(key: String, file: OpenFile) {
        if (file.state.value.isEdited) files[key] = file else files.remove(key)
    }

    fun confirmMerge(pullRequest: PullRequest) {
        val details = pullRequest.details ?: return
        val method = details.defaultMergeMethod ?: details.mergeMethods.firstOrNull() ?: return
        val how = when (method) {
            MergeMethod.Merge -> "with a merge commit"
            MergeMethod.Squash -> "as one commit"
            MergeMethod.Rebase -> "by rebasing"
        }
        confirmation = Confirmation(
            "Merge #${pullRequest.number} into ${details.targetBranch}?",
            "“${details.title}” goes into ${pullRequest.repository.name} $how.", "Merge",
        ) { perform(Command.MergePullRequest(MergePullRequest(pullRequest.id, details.commit, method))) }
    }

    /** The server only deletes what the user saw here. If more has changed, it asks again. */
    fun confirmDiscard(worktree: Worktree, message: String, snapshot: String) {
        confirmation = Confirmation(
            "Delete this folder and what is only in it?",
            "$message Changes that are not committed are lost. Commits stay in the repository, on the " +
                "branch ${worktree.branch}.", "Delete",
        ) { perform(Command.RemoveWorktree(RemoveWorktree(worktree.id, snapshot))) }
    }

    /** Returns what went wrong, if anything. */
    suspend fun createChat(create: CreateChat, message: String): String? {
        val session = session ?: return null
        return when (val outcome = session.perform(Command.CreateChat(create))) {
            is CommandOutcome.ChatCreated -> {
                session.sendMessage(outcome.data.chatId, message)
                showNew(outcome.data.chatId, session)
                null
            }
            is CommandOutcome.Failed -> outcome.data.message
            else -> null
        }
    }

    /** Returns what went wrong, if anything. The settings are for the project's own chat. */
    suspend fun createProject(create: CreateProject, settings: ChatSettings?, message: String): String? {
        val session = session ?: return null
        return when (val outcome = session.perform(Command.CreateProject(create))) {
            is CommandOutcome.ProjectCreated -> {
                val chatId = outcome.data.chatId
                // Before the message, so that the first answer already uses them.
                if (settings != null) {
                    val edit = session.perform(Command.EditChatSettings(EditChatSettings(chatId, settings)))
                    if (edit is CommandOutcome.Failed) alert = edit.data.message
                }
                session.sendMessage(chatId, message)
                showNew(chatId, session)
                null
            }
            is CommandOutcome.Failed -> outcome.data.message
            else -> null
        }
    }

    private fun showNew(chatId: ChatId, from: ServerSession) {
        // Another server can be on screen by now.
        if (from !== session) return
        screens.clear()
        open(Screen.ChatScreen(chatId))
    }
}
