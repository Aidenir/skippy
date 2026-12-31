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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import skipper.core.Status
import skipper.core.projectsHaveStartFolders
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
    var pickedFolder by rememberSaveable { mutableStateOf<String?>(null) }
    var keepsFolder by rememberSaveable { mutableStateOf(true) }
    val startFolder = here.overview.settings.startFolderFor(isProject, pickedFolder)
    var failure by remember { mutableStateOf<String?>(null) }
    var isBusy by remember { mutableStateOf(false) }

    val canStart = !isBusy && if (isProject) ticket != null || message.isNotBlank() else startFolder != null
    fun start() {
        isBusy = true
        failure = null
        // In the scope of the app, so that turning the phone does not stop it halfway.
        model.scope.launch {
            failure = keepStartFolder(here, startFolder, isProject, keepsFolder) ?: if (isProject) {
                // A ticket alone would leave the project's agent with nothing to do.
                val text = message.trim().ifEmpty { "Start on ${ticket?.key}." }
                model.createProject(
                    CreateProject(
                        agentId = agentId, ticketId = ticket?.id, repositoryFolders = folders, startFolder = startFolder),
                    settings, text)
            } else model.createChat(CreateChat(agentId = agentId, settings = settings, folder = startFolder), message.trim())
            isBusy = false
        }
    }

    Page("New", here.session.server.name) {
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(vertical = 16.dp),
            Arrangement.spacedBy(12.dp),
        ) {
            val inset = Modifier.padding(horizontal = 20.dp)
            Box(inset) { Choices(listOf("Trip", "Quick chat"), if (isProject) 0 else 1) { isProject = it == 0 } }
            Field(
                message, { message = it }, if (isProject && ticket != null) "Anything to add to the ticket?" else "What should be done?",
                inset.fillMaxWidth(), minLines = 3, maxLines = 8,
                options = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences))
            if (isProject) TicketPicker(ticket) { ticket = it }
            if (!isProject || here.overview.settings.projectsHaveStartFolders) {
                StartFolderPicker(isProject, startFolder, keepsFolder, { keepsFolder = it }) { pickedFolder = it }
            }
            if (isProject) RepositoryPicker(folders, isExtra = startFolder != null) { folders = it }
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
internal fun found(search: String, query: (String) -> Query) = place.let { here ->
    produceState<QueryOutcome?>(null, search, here.state.status == Status.Online) {
        if (here.state.status != Status.Online) return@produceState
        if (search.isNotEmpty()) delay(300)
        value = here.session.ask(query(search))
    }
}

@Composable
internal fun ChosenRow(title: String, action: String, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Words(title, Modifier.weight(1f), maxLines = 2)
    LinkText(action, onClick = onClick)
}
