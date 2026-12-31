package skipper.core

import skipper.protocol.AgentCommand
import skipper.protocol.AgentOptions
import skipper.protocol.FoundFile

/** The word at the cursor that a list can complete: a file after @, or a command after /. */
data class Completion(
    val kind: Kind,
    /** What was typed after the mark. */
    val query: String,
    /** Where the word with its mark is. */
    val start: Int, val end: Int,
) {
    enum class Kind { File, Command }

    companion object {
        /** Null when the cursor is not at the end of such a word. */
        fun find(text: CharSequence, cursor: Int): Completion? {
            if (cursor < text.length && !text[cursor].isWhitespace()) return null
            val before = text.substring(0, cursor)
            val start = before.indexOfLast { it.isWhitespace() } + 1
            val word = before.substring(start)
            val kind = when {
                word.startsWith("@") -> Kind.File
                // Commands only work at the start. A path such as /usr/bin is not one.
                word.startsWith("/") && start == 0 && '/' !in word.drop(1) -> Kind.Command
                else -> return null
            }
            return Completion(kind, word.drop(1), start, cursor)
        }
    }
}

/** What takes the place of the word. A folder has no space after it, so that the user can go on inside it. */
val FoundFile.completed get() = if (isFolder) "@$path/" else "@$path "

/** The commands that match what was typed after the slash. Names that start with it go first. */
fun AgentOptions.commands(text: String): List<AgentCommand> =
    commands.filter { it.name.contains(text, ignoreCase = true) }
        .sortedBy { !it.name.startsWith(text, ignoreCase = true) }
