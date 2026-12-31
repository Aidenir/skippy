package skipper.app.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import skipper.core.ServerSession
import skipper.core.Status
import skipper.core.isRepositoryAddress
import skipper.core.summary
import skipper.protocol.*

/** Starts a project or a quick chat. */
@Composable
fun NewWorkPage(startsWithProject: Boolean) {
    val here = place
    val model = here.model
    var isProject by rememberSaveable { mutableStateOf(startsWithProject) }
    var message by rememberSaveable { mutableStateOf("") }
    var chosenAgent by rememberSaveable { mutableStateOf<String?>(null) }
    val agentId = chosenAgent ?: here.state.defaultAgentId ?: return Page("New", here.session.server.name) {
        Note(if (here.state.serverVersion == null) "Loading…" else "The server has no agents yet.")
    }
    // A choice for one agent means nothing for the other.
    var settings by remember(agentId) { mutableStateOf<ChatSettings?>(null) }
    var ticket by remember { mutableStateOf<Ticket?>(null) }
    var folders by rememberSaveable { mutableStateOf(emptyList<String>()) }
    val startFolder = here.overview.settings.startFolder
    var folder by rememberSaveable { mutableStateOf<String?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var isBusy by remember { mutableStateOf(false) }

    val canStart = !isBusy && if (isProject) ticket != null || message.isNotBlank() else folder ?: startFolder != null
    fun start() {
        isBusy = true
        failure = null
        // In the scope of the app, so that turning the phone does not stop it halfway.
        model.scope.launch {
            failure = if (isProject) {
                // A ticket alone would leave the project's agent with nothing to do.
                val text = message.trim().ifEmpty { "Start on ${ticket?.key}." }
                model.createProject(
                    CreateProject(agentId = agentId, ticketId = ticket?.id, repositoryFolders = folders), settings, text)
            } else startChat(here, CreateChat(agentId = agentId, settings = settings), folder, message.trim())
            isBusy = false
        }
    }

    Page("New", here.session.server.name) {
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(vertical = 16.dp),
            Arrangement.spacedBy(12.dp),
        ) {
            val inset = Modifier.padding(horizontal = 20.dp)
            Box(inset) { Choices(listOf("Project", "Quick chat"), if (isProject) 0 else 1) { isProject = it == 0 } }
            Field(
                message, { message = it }, if (isProject && ticket != null) "Anything to add to the ticket?" else "What should be done?",
                inset.fillMaxWidth(), minLines = 3, maxLines = 8,
                options = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences))
            if (isProject) {
                TicketPicker(ticket) { ticket = it }
                RepositoryPicker(folders) { folders = it }
            } else FolderPicker(startFolder, folder) { folder = it }
            GroupTitle("Agent")
            Row(inset.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                for (agent in here.state.agents) {
                    Chip(agent.name, agent.id == agentId, palette.agent(agent.id)) { chosenAgent = agent.id }
                }
            }
            ModelLink(agentId, settings ?: here.state.defaults(agentId)) { settings = it }
        }
        Column(Modifier.padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(8.dp)) {
            failure?.let { Small(it, color = palette.red) }
            MainButton(if (isBusy) "Starting…" else "Start", Modifier.fillMaxWidth(), canStart, ::start)
        }
    }
}

/** The first folder that is ever chosen becomes the one for all new chats. */
private suspend fun startChat(here: Place, create: CreateChat, folder: String?, message: String): String? {
    if (folder != null && here.overview.settings.startFolder == null) {
        val outcome = here.session.perform(Command.EditSettings(EditSettings(startFolder = folder)))
        if (outcome is CommandOutcome.Failed) return outcome.data.message
        return here.model.createChat(create, message)
    }
    return here.model.createChat(create.copy(folder = folder), message)
}

@Composable
private fun ModelLink(agentId: AgentId, settings: ChatSettings, choose: (ChatSettings) -> Unit) {
    val options = agentOptions(agentId)
    val canPlan = place.state.agents.firstOrNull { it.id == agentId }?.abilities?.planFirst == true
    var isOpen by rememberSaveable { mutableStateOf(false) }
    val summary = options.summary(settings) ?: if (canPlan) "How it works" else return
    Box(Modifier.padding(horizontal = 20.dp)) {
        LinkText(summary + if (settings.planFirst) ", plan first" else "") { isOpen = true }
    }
    if (isOpen) Sheet({ isOpen = false }) { ModelChoices(agentId, options, settings, canPlan, choose) }
}

/** Finds a ticket in Linear to start from. Without a search, it shows the user's own. */
@Composable
private fun TicketPicker(ticket: Ticket?, choose: (Ticket?) -> Unit) {
    val here = place
    val isConnected = here.overview.services[ServiceId.Linear]?.state is ServiceState.Connected
    GroupTitle("Linear ticket, if there is one")
    if (ticket != null) return ChosenRow("${ticket.key}  ${ticket.title}", "Change") { choose(null) }
    if (!isConnected) return Small(
        "Linear is not connected. You can connect it in the Mac app.", Modifier.padding(horizontal = 20.dp))
    var search by rememberSaveable { mutableStateOf("") }
    Field(search, { search = it }, "Search, or paste a link", Modifier.fillMaxWidth().padding(horizontal = 20.dp))
    val outcome by found(search) { Query.FindTickets(FindTicketsQuery(it, 6u)) }
    (outcome as? QueryOutcome.Failed)?.let {
        Small(it.data.message, Modifier.padding(horizontal = 20.dp), palette.red)
    }
    for (one in (outcome as? QueryOutcome.Tickets)?.data?.tickets.orEmpty()) {
        ListRow(one.title, "${one.key} · ${one.state.name}", hasMarkColumn = false) { choose(one) }
    }
}

/** Asks the server after a pause in the typing. */
@Composable
private fun found(search: String, query: (String) -> Query) = place.let { here ->
    produceState<QueryOutcome?>(null, search, here.state.status == Status.Online) {
        if (here.state.status != Status.Online) return@produceState
        if (search.isNotEmpty()) delay(300)
        value = here.session.ask(query(search))
    }
}

@Composable
private fun ChosenRow(title: String, action: String, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Words(title, Modifier.weight(1f), maxLines = 2)
    LinkText(action, onClick = onClick)
}

@Composable
private fun RepositoryPicker(folders: List<String>, change: (List<String>) -> Unit) {
    val here = place
    val model = here.model
    var search by rememberSaveable { mutableStateOf("") }
    var isCloning by remember { mutableStateOf(false) }
    // Cloning takes minutes, and other folders can be added in the meantime.
    val latest = androidx.compose.runtime.rememberUpdatedState(folders)
    fun add(path: String) {
        if (path !in latest.value) change(latest.value + path)
        search = ""
    }
    GroupTitle("Repositories it works in")
    for (path in folders) ChosenRow(path.substringAfterLast('/'), "Remove") { change(folders - path) }
    Field(
        search, { search = it }, "Search, or paste an address", Modifier.fillMaxWidth().padding(horizontal = 20.dp),
        options = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri))
    if (isCloning) {
        Small("Copying it to the server. This can take a few minutes.", Modifier.padding(horizontal = 20.dp))
    } else if (isRepositoryAddress(search)) {
        OtherButton("Copy it to the server", Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
            isCloning = true
            model.scope.launch {
                val outcome = clone(here.session, search.trim())
                isCloning = false
                outcome.fold(::add) { model.alert = it.message }
            }
        }
    }
    FolderResults(search, repositoriesOnly = true, folders, ::add)
}

private suspend fun clone(session: ServerSession, address: String): Result<String> =
    when (val outcome = session.perform(Command.CloneRepository(CloneRepository(address)))) {
        is CommandOutcome.RepositoryCloned -> Result.success(outcome.data.folder)
        is CommandOutcome.Failed -> Result.failure(Exception(outcome.data.message))
        else -> Result.failure(Exception("The server did not say where it is."))
    }

@Composable
private fun FolderResults(search: String, repositoriesOnly: Boolean, without: List<String>, choose: (String) -> Unit) {
    val outcome by found(search) { Query.FindFolders(FindFoldersQuery(it, repositoriesOnly, 8u)) }
    (outcome as? QueryOutcome.Failed)?.let {
        Small(it.data.message, Modifier.padding(horizontal = 20.dp), palette.red)
    }
    for (found in (outcome as? QueryOutcome.Folders)?.data?.folders.orEmpty().filter { it.path !in without }) {
        ListRow(found.path.substringAfterLast('/').ifEmpty { "/" }, found.path, hasMarkColumn = false) {
            choose(found.path)
        }
    }
}

/** Where a quick chat starts. It is asked for once, and then only on request. */
@Composable
private fun FolderPicker(startFolder: String?, folder: String?, choose: (String?) -> Unit) {
    var isChoosing by rememberSaveable { mutableStateOf(false) }
    var search by rememberSaveable { mutableStateOf("") }
    GroupTitle("Folder on the server")
    val current = folder ?: startFolder
    if (current != null && !isChoosing) return ChosenRow(current, "Change") { isChoosing = true }
    if (startFolder == null) {
        Small("You choose it once, and new chats start there too.", Modifier.padding(horizontal = 20.dp))
    }
    Field(
        search, { search = it }, "Search, or type a path", Modifier.fillMaxWidth().padding(horizontal = 20.dp),
        options = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri))
    FolderResults(search, repositoriesOnly = false, emptyList()) {
        choose(it)
        isChoosing = false
    }
}
