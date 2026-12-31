package skipper.core

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import skipper.protocol.*

/** A file on the server that the user reads or edits. */
class OpenFile(val place: FilesPlace, val path: String, private val session: ServerSession) {
    sealed interface Status {
        data object Loading : Status
        data object Text : Status
        /** Named, but not opened. */
        data object Binary : Status
        data object TooLarge : Status
        data class Failed(val reason: String) : Status
    }

    /** Someone else changed the file while the user was editing it. */
    sealed interface Conflict {
        data class Changed(val theirs: TextFile) : Conflict
        data object Gone : Conflict
        /** It is not text any more, or too large. */
        data object Unreadable : Conflict
    }

    data class State(
        val status: Status = Status.Loading,
        /** What the editor shows. */
        val text: String = "",
        /** What was last read or saved. */
        val saved: TextFile? = null,
        val conflict: Conflict? = null,
        val isSaving: Boolean = false,
        /** Why the last save did not work. */
        val failure: String? = null,
        /** Counts up when the text was replaced by something else than typing. */
        val generation: Int = 0,
    ) {
        val isEdited get() = status == Status.Text && saved != null && text != saved.text
    }

    private val mutableState = MutableStateFlow(State())
    val state: StateFlow<State> = mutableState.asStateFlow()

    fun edit(text: String) = mutableState.update { it.copy(text = text) }

    /** Reads the file, unless that would lose what the user typed. */
    suspend fun reload() {
        val before = state.value
        if (before.isEdited || before.isSaving) return
        val outcome = read()
        // The user can have typed something in the meantime.
        if (state.value.isEdited || state.value.isSaving || state.value.text != before.text) return
        when (outcome) {
            is QueryOutcome.File -> when (val content = outcome.data) {
                is FileContent.Text -> show(content.data)
                FileContent.Binary -> mutableState.update { it.copy(status = Status.Binary) }
                FileContent.TooLarge -> mutableState.update { it.copy(status = Status.TooLarge) }
            }
            // What is on screen is better than nothing while the server is away.
            is QueryOutcome.Failed ->
                if (before.status != Status.Text || outcome.data.reason != FailureReason.WrongState) {
                    mutableState.update { it.copy(status = Status.Failed(outcome.data.message)) }
                }
            else -> Unit
        }
    }

    suspend fun save() = save(state.value.saved?.version)

    /** Saves the user's text in the place of what is there now. */
    suspend fun keepMine() {
        when (val conflict = state.value.conflict) {
            is Conflict.Changed -> save(conflict.theirs.version)
            Conflict.Gone -> save(null)
            Conflict.Unreadable, null -> Unit
        }
    }

    /** Lets go of what the user typed. */
    fun takeTheirs() {
        (state.value.conflict as? Conflict.Changed)?.let { show(it.theirs) }
    }

    private fun show(file: TextFile) {
        mutableState.update { State(Status.Text, file.text, file, generation = it.generation + 1) }
    }

    private suspend fun save(version: String?) {
        val sent = state.value
        if (sent.status != Status.Text || sent.isSaving) return
        mutableState.update { it.copy(isSaving = true, failure = null) }
        try {
            when (val outcome = session.perform(Command.SaveFile(SaveFile(place, path, sent.text, version)))) {
                is CommandOutcome.FileSaved -> mutableState.update {
                    it.copy(saved = TextFile(sent.text, outcome.data.version), conflict = null)
                }
                is CommandOutcome.FileChanged -> findConflict(isGone = outcome.data.version == null)
                is CommandOutcome.Failed -> mutableState.update { it.copy(failure = outcome.data.message) }
                else -> mutableState.update { it.copy(failure = "The server gave an answer this app does not know.") }
            }
        } finally {
            mutableState.update { it.copy(isSaving = false) }
        }
    }

    private suspend fun findConflict(isGone: Boolean) {
        val outcome = if (isGone) null else read()
        val conflict = when {
            outcome == null -> Conflict.Gone
            outcome is QueryOutcome.File ->
                (outcome.data as? FileContent.Text)?.let { Conflict.Changed(it.data) } ?: Conflict.Unreadable
            outcome is QueryOutcome.Failed && outcome.data.reason == FailureReason.NotFound -> Conflict.Gone
            else -> null
        }
        mutableState.update {
            if (conflict != null) it.copy(conflict = conflict)
            else it.copy(failure = (outcome as? QueryOutcome.Failed)?.data?.message)
        }
    }

    private suspend fun read() = session.ask(Query.ReadFile(ReadFileQuery(place, path)))
}
