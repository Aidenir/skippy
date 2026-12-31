package skipper.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.connectbot.terminal.ModifierManager
import org.connectbot.terminal.Terminal as TerminalScreen
import org.connectbot.terminal.TerminalEmulator
import org.connectbot.terminal.TerminalEmulatorFactory
import org.connectbot.terminal.VTermKey
import skipper.app.AppModel
import skipper.app.Confirmation
import skipper.app.Screen
import skipper.core.ServerSession
import skipper.core.Status
import skipper.core.TerminalAttachment
import skipper.core.TerminalSize
import skipper.core.ending
import skipper.core.endedWell
import skipper.core.isRunning
import skipper.core.isTerminalAnswer
import skipper.core.name
import skipper.core.terminalPlace
import skipper.core.terminals
import skipper.protocol.*

/** The terminals beside a chat, whichever app they were opened in. */
@Composable
fun TerminalsPage(chatId: ChatId) {
    val here = place
    val chat = here.overview.chats[chatId] ?: return Missing("This chat is not on the server.")
    val terminals = here.overview.terminals(chat)
    var isOpening by remember { mutableStateOf(false) }
    Page("Terminals", here.overview.name(chat)) {
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 12.dp)) {
            if (terminals.isEmpty()) item {
                Note("A terminal runs on the server, in the folder of this chat. It keeps running when you leave.")
            }
            items(terminals, { it.id }) { terminal ->
                ListRow(terminal.name, terminal.ending ?: terminal.folder, hasMarkColumn = false) {
                    here.model.open(Screen.TerminalScreen(terminal.id))
                }
            }
        }
        MainButton(
            "New terminal", Modifier.fillMaxWidth().padding(20.dp, 12.dp),
            enabled = !isOpening && here.state.status == Status.Online,
        ) {
            isOpening = true
            here.model.openTerminal(chatId, here.overview.terminalPlace(chat)) { isOpening = false }
        }
    }
}

/** Always dark, because programs choose their colors for that. */
private object TerminalColors {
    val back = Color(0xff1c1917)
    val text = Color(0xfffafaf9)
    val keys = Color(0xff292524)
    val chosen = Color(0xff57534e)
    val ansi = longArrayOf(
        0xff44403c, 0xfff87171, 0xff34d399, 0xfffbbf24, 0xff7db4fb, 0xffb79bfa, 0xff5eead4, 0xffd6d3d1,
        0xff78716c, 0xfffca5a5, 0xff6ee7b7, 0xfffcd34d, 0xffa5cbfd, 0xffd0bcfd, 0xff99f6e4, 0xfffafaf9,
    ).map { it.toInt() }.toIntArray()
}

private val emptyScreen = "\u001bc\u001b[3J".toByteArray()

/** Draws one terminal, and passes on what is typed. */
private class TerminalDrawing(session: ServerSession, id: TerminalId) {
    /** Hold for the next key only, because a phone cannot press two at once. */
    var isCtrl by mutableStateOf(false)
    var isAlt by mutableStateOf(false)

    val modifiers = object : ModifierManager {
        override fun isCtrlActive() = isCtrl
        override fun isAltActive() = isAlt
        override fun isShiftActive() = false
        override fun clearTransients() {
            isCtrl = false
            isAlt = false
        }
    }

    val emulator: TerminalEmulator = TerminalEmulatorFactory.create(
        defaultForeground = TerminalColors.text, defaultBackground = TerminalColors.back,
        onKeyboardInput = { if (!isTerminalAnswer(it)) type(it) },
        onResize = { resize(TerminalSize(it.columns, it.rows)) },
        autoDetectUrls = true, maxScrollbackLines = 5000,
    )

    private val attachment: TerminalAttachment = session.attach(id) { output ->
        if (output.reset) emulator.writeInput(emptyScreen)
        emulator.writeInput(output.bytes)
    }

    private fun type(bytes: ByteArray) = attachment.send(bytes)
    private fun resize(size: TerminalSize) = attachment.resize(size)

    init {
        emulator.applyColorScheme(
            TerminalColors.ansi, TerminalColors.text.toArgb(), TerminalColors.back.toArgb())
    }

    fun press(key: Int) {
        emulator.dispatchKey((if (isAlt) ALT else 0) or (if (isCtrl) CTRL else 0), key)
        modifiers.clearTransients()
    }

    fun close() {
        attachment.detach()
        emulator.close()
    }

    private companion object {
        const val ALT = 2
        const val CTRL = 4
    }
}

@Composable
fun TerminalPage(id: TerminalId) {
    val here = place
    val model = here.model
    val terminal = here.overview.terminals[id]
    // The shell was left with "exit", or the terminal was closed, here or in another app.
    val isOver = terminal == null || terminal.endedWell
    val isOnline = here.state.status == Status.Online
    LaunchedEffect(isOver, isOnline) {
        if (!isOver || !isOnline) return@LaunchedEffect
        if (terminal != null) model.perform(Command.CloseTerminal(CloseTerminal(id)))
        if (model.screens.lastOrNull() == Screen.TerminalScreen(id)) model.back()
    }
    if (terminal == null) return Missing("This terminal was closed.")

    val drawing = remember(id) { TerminalDrawing(here.session, id) }
    DisposableEffect(drawing) { onDispose { drawing.close() } }
    val links = LocalUriHandler.current
    Page(terminal.name, terminal.folder, { PageAction("Close") { model.closeTerminal(terminal) } }) {
        Column(Modifier.weight(1f).background(TerminalColors.back)) {
            TerminalScreen(
                drawing.emulator, Modifier.weight(1f).fillMaxWidth().padding(horizontal = 6.dp),
                initialFontSize = 12.sp, backgroundColor = TerminalColors.back,
                foregroundColor = TerminalColors.text, keyboardEnabled = terminal.isRunning,
                modifierManager = drawing.modifiers,
                // What a program prints can try to open anything.
                onHyperlinkClick = { url ->
                    if (url.startsWith("https://") || url.startsWith("http://") || url.startsWith("mailto:")) {
                        try {
                            links.openUri(url)
                        } catch (_: IllegalArgumentException) {
                            model.alert = "There is no app on this phone that can open it."
                        }
                    }
                })
            val ending = terminal.ending
            if (ending != null) Words(ending, Modifier.padding(16.dp, 12.dp), TerminalColors.text, 15.sp)
            else KeyRow(drawing)
        }
    }
}

/** The keys that a phone's keyboard lacks. */
@Composable
private fun KeyRow(drawing: TerminalDrawing) {
    val clipboard = LocalClipboard.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    Row(Modifier.fillMaxWidth().background(TerminalColors.keys).horizontalScroll(rememberScrollState())) {
        Key("Esc", "Escape") { drawing.press(VTermKey.ESCAPE) }
        Key("Tab", "Tab") { drawing.press(VTermKey.TAB) }
        Key("Ctrl", "Control", drawing.isCtrl) { drawing.isCtrl = !drawing.isCtrl }
        Key("Alt", "Alt", drawing.isAlt) { drawing.isAlt = !drawing.isAlt }
        Key("←", "Left") { drawing.press(VTermKey.LEFT) }
        Key("↓", "Down") { drawing.press(VTermKey.DOWN) }
        Key("↑", "Up") { drawing.press(VTermKey.UP) }
        Key("→", "Right") { drawing.press(VTermKey.RIGHT) }
        Key("Paste", "Paste") {
            scope.launch {
                val clip = clipboard.getClipEntry()?.clipData?.takeIf { it.itemCount > 0 }
                val text = clip?.getItemAt(0)?.coerceToText(context)?.toString()
                if (!text.isNullOrEmpty()) drawing.emulator.pasteText(text)
            }
        }
    }
}

/** [isHeld] is only for a key that waits for the next one. */
@Composable
private fun Key(text: String, label: String, isHeld: Boolean? = null, onClick: () -> Unit) = Box(
    Modifier.height(48.dp).widthIn(min = 48.dp)
        .background(if (isHeld == true) TerminalColors.chosen else TerminalColors.keys)
        .clickable(role = Role.Button, onClick = onClick)
        .semantics {
            contentDescription = label
            if (isHeld != null) toggleableState = ToggleableState(isHeld)
        }.padding(horizontal = 12.dp),
    Alignment.Center,
) { Words(text, color = TerminalColors.text, size = 15.sp) }

private fun AppModel.openTerminal(chatId: ChatId, place: TerminalPlace, finished: () -> Unit) {
    val session = session ?: return finished()
    scope.launch {
        val size = TerminalSize.standard
        when (val outcome = session.perform(Command.OpenTerminal(OpenTerminal(place, size.columns, size.rows)))) {
            is CommandOutcome.TerminalOpened -> {
                val id = outcome.data.terminalId
                // The answer can be here before the terminal itself.
                withTimeoutOrNull(5000) { session.state.first { id in it.overview.terminals } }
                // The user can have gone somewhere else meanwhile. It is in the list then.
                val isWaiting = session === this@openTerminal.session &&
                    screens.lastOrNull() == Screen.Terminals(chatId)
                if (isWaiting) open(Screen.TerminalScreen(id))
            }
            is CommandOutcome.Failed -> alert = outcome.data.message
            else -> Unit
        }
        finished()
    }
}

private fun AppModel.closeTerminal(terminal: Terminal) {
    val close = { perform(Command.CloseTerminal(CloseTerminal(terminal.id))) }
    if (!terminal.isRunning) close()
    else confirmation = Confirmation(
        "Close “${terminal.name}”?", "Whatever is running in this terminal stops.", "Close") { close() }
}
