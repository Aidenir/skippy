package skipper.app.ui

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import skipper.core.ServerSession
import skipper.core.adding
import skipper.core.foldersToStartIn
import skipper.core.isRepositoryAddress
import skipper.core.projectsHaveStartFolders
import skipper.protocol.*

/** What is picked when a project should start without a folder. */
private const val NOWHERE = ""

/** The folder that new work starts in, which is the usual one until the user picks another. */
internal fun ServerSettings.startFolderFor(isProject: Boolean, picked: String?): String? = when {
    isProject && (picked == NOWHERE || !projectsHaveStartFolders) -> null
    picked.isNullOrEmpty() -> foldersToStartIn.firstOrNull()
    else -> picked
}

/** Puts a new start folder on the server's list if the user wants that. Returns what went wrong, if anything. */
internal suspend fun keepStartFolder(here: Place, folder: String?, isProject: Boolean, keeps: Boolean): String? {
    val settings = here.overview.settings
    if (folder == null || folder in settings.foldersToStartIn) return null
    // An older server only knows one, so another folder there is for a single chat.
    val isWanted = if (settings.projectsHaveStartFolders) keeps else !isProject && settings.startFolder == null
    if (!isWanted) return null
    val outcome = here.session.perform(Command.EditSettings(settings.adding(folder)))
    return (outcome as? CommandOutcome.Failed)?.data?.message
}

/** Where the work starts. The usual folder is chosen already, so that most work starts without a choice. */
@Composable
internal fun StartFolderPicker(
    isProject: Boolean, folder: String?, keeps: Boolean, changeKeeps: (Boolean) -> Unit, pick: (String) -> Unit,
) {
    val settings = place.overview.settings
    val known = settings.foldersToStartIn
    val inset = Modifier.padding(horizontal = 20.dp)
    var isChoosing by rememberSaveable { mutableStateOf(false) }
    fun choose(path: String) {
        pick(path)
        isChoosing = false
    }
    GroupTitle("Start folder")
    if (isChoosing || folder == null && !isProject) {
        for (path in known) Option(folderName(path), path == folder, note = path) { choose(path) }
        if (isProject) Option("None", folder == null) { choose(NOWHERE) }
        FolderSearch(known, ::choose)
    } else {
        ChosenRow(folder ?: "None", "Change") { isChoosing = true }
        if (folder != null && folder !in known && settings.projectsHaveStartFolders) {
            SwitchRow("Keep it in the list of start folders", null, keeps, changeKeeps)
        }
    }
    // Picking a folder is the user's yes to this, so it has to be said here.
    if (isProject && folder != null) {
        Small("Agents can use every repository in it that you trust, without asking again.", inset)
    }
}

@Composable
private fun FolderSearch(without: List<String>, choose: (String) -> Unit) {
    var search by rememberSaveable { mutableStateOf("") }
    FolderField(search, "Search, or type a path") { search = it }
    FolderResults(search, repositoriesOnly = false, without, choose)
}

@Composable
private fun FolderField(text: String, hint: String, change: (String) -> Unit) = Field(
    text, change, hint, Modifier.fillMaxWidth().padding(horizontal = 20.dp),
    options = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri))

private fun folderName(path: String) = path.substringAfterLast('/').ifEmpty { "/" }

@Composable
internal fun RepositoryPicker(folders: List<String>, isExtra: Boolean, change: (List<String>) -> Unit) {
    val here = place
    val model = here.model
    var search by rememberSaveable { mutableStateOf("") }
    var isCloning by remember { mutableStateOf(false) }
    // Cloning takes minutes, and other folders can be added in the meantime.
    val latest = rememberUpdatedState(folders)
    fun add(path: String) {
        if (path !in latest.value) change(latest.value + path)
        search = ""
    }
    GroupTitle(if (isExtra) "Other repositories it works in" else "Repositories it works in")
    for (path in folders) ChosenRow(path.substringAfterLast('/'), "Remove") { change(folders - path) }
    FolderField(search, "Search, or paste an address") { search = it }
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
        ListRow(folderName(found.path), found.path, hasMarkColumn = false) {
            choose(found.path)
        }
    }
}
