package skipper.core

import skipper.protocol.EditSettings
import skipper.protocol.ServerSettings

/** The folders to choose from, with the usual one first. */
val ServerSettings.foldersToStartIn: List<String>
    get() = (listOfNotNull(startFolder) + startFolders.orEmpty()).distinct()

/** Whether projects can have one too. Older servers would ignore it without a word. */
val ServerSettings.projectsHaveStartFolders: Boolean get() = startFolders != null

/** Adds a start folder. Older servers only know one, which this replaces. */
fun ServerSettings.adding(startFolder: String) =
    if (projectsHaveStartFolders) EditSettings(addStartFolder = startFolder) else EditSettings(startFolder = startFolder)
