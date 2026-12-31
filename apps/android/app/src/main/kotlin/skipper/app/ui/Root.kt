package skipper.app.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.app.AppModel
import skipper.app.Look
import skipper.app.Screen
import skipper.app.Tab
import skipper.core.ServerSession
import skipper.core.SessionState
import skipper.core.Status

/** What a screen shows and acts on. */
class Place(val model: AppModel, val session: ServerSession, val state: SessionState) {
    val overview get() = state.overview
}

private val LocalPlace = staticCompositionLocalOf<Place> { error("No server") }

val place: Place @Composable get() = LocalPlace.current

@Composable
fun Root(model: AppModel) {
    val isDark = when (model.saved.look) {
        Look.System -> isSystemInDarkTheme()
        Look.Light -> false
        Look.Dark -> true
    }
    SkipperTheme(isDark) {
        BarColors(isDark)
        Box(Modifier.fillMaxSize().background(palette.panel)) {
            val session = model.session
            if (session == null || model.screens.lastOrNull() == Screen.PairServer) {
                BackHandler(session != null) { model.back() }
                PairScreen(model, canGoBack = session != null)
            } else key(session.server.id) {
                val state by session.state.collectAsState()
                CompositionLocalProvider(LocalPlace provides Place(model, session, state)) { Screens(model) }
            }
        }
        Dialogs(model)
    }
}

@Composable
private fun Screens(model: AppModel) {
    val screen = model.screens.lastOrNull()
    BackHandler(screen != null || model.tab != Tab.NeedsYou) {
        if (screen != null) model.back() else model.tab = Tab.NeedsYou
    }
    // Keeps how far a list was scrolled, and what was written, while another screen is on top.
    val holder = rememberSaveableStateHolder()
    val current = model.screens.map { it.toString() }.toSet()
    var known by remember { mutableStateOf(current) }
    LaunchedEffect(current) {
        (known - current).forEach(holder::removeState)
        known = current
    }
    holder.SaveableStateProvider(screen?.toString() ?: model.tab.name) {
        when (screen) {
            null -> Tabs(model)
            is Screen.ChatScreen -> {
                // A notification can open a chat before it is known that the chat belongs to a task.
                val taskId = place.overview.chats[screen.chatId]?.taskId
                if (taskId != null) TaskPage(taskId) else ChatPage(screen.chatId)
            }
            is Screen.TaskScreen -> TaskPage(screen.taskId)
            is Screen.ChangesScreen -> ChangesPage(screen.pullRequestId)
            is Screen.Folder -> FolderPage(screen.chatId, screen.path)
            is Screen.File -> FilePage(screen.chatId, screen.path)
            is Screen.Terminals -> TerminalsPage(screen.chatId)
            is Screen.TerminalScreen -> TerminalPage(screen.terminalId)
            is Screen.NewWork -> NewWorkPage(screen.isProject)
            Screen.PairServer -> Unit
        }
    }
}

@Composable
private fun Tabs(model: AppModel) = Column(Modifier.fillMaxSize()) {
    Column(Modifier.weight(1f).statusBarsPadding()) {
        TabTitle(model)
        ConnectionNote()
        when (model.tab) {
            Tab.NeedsYou -> NeedsYouTab()
            Tab.Projects -> ProjectsTab()
            Tab.Chats -> ChatsTab()
            Tab.Settings -> SettingsTab()
        }
    }
    val waiting = place.overview.needsYou.size
    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
    Row(Modifier.fillMaxWidth().background(palette.sidebar).navigationBarsPadding().padding(vertical = 8.dp)) {
        for (tab in Tab.entries) TabButton(tab, model.tab == tab, if (tab == Tab.NeedsYou) waiting else 0) {
            model.tab = tab
        }
    }
}

@Composable
private fun TabTitle(model: AppModel) = Row(
    Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically,
) {
    Words(
        model.tab.title, Modifier.weight(1f).semantics { heading() }, size = 24.sp, weight = FontWeight.SemiBold)
    ServerMenu(model)
    if (model.tab == Tab.Projects || model.tab == Tab.Chats) {
        val isProject = model.tab == Tab.Projects
        IconAction(Icons.plus, if (isProject) "New trip" else "New chat") { model.open(Screen.NewWork(isProject)) }
    }
}

/** Which server everything on screen belongs to. */
@Composable
private fun ServerMenu(model: AppModel) = Box {
    var isOpen by remember { mutableStateOf(false) }
    Row(
        Modifier.clip(RoundedCornerShape(10.dp)).clickable(onClickLabel = "Choose a server") { isOpen = true }
            .height(48.dp).padding(horizontal = 12.dp),
        Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
    ) {
        Small(place.session.server.name, maxLines = 1)
        Icon(Icons.down, null, Modifier.size(16.dp), palette.muted)
    }
    DropdownMenu(isOpen, { isOpen = false }) {
        for (server in model.saved.servers.filter { it.id in model.sessions }) {
            val state by model.sessions.getValue(server.id).state.collectAsState()
            val waiting = state.overview.needsYou.size
            DropdownMenuItem(
                { Words(server.name) },
                {
                    isOpen = false
                    model.choose(server)
                },
                leadingIcon = {
                    if (server.id == place.session.server.id) Icon(Icons.check, "On screen", Modifier.size(18.dp))
                },
                trailingIcon = { if (waiting > 0) Badge(waiting) })
        }
        DropdownMenuItem({ Words("Pair another server") }, {
            isOpen = false
            model.open(Screen.PairServer)
        }, leadingIcon = { Icon(Icons.plus, null, Modifier.size(18.dp)) })
    }
}

/** Says so when what is on screen may be old. */
@Composable
fun ConnectionNote() {
    val text = when (val status = place.state.status) {
        Status.Online -> return
        Status.Connecting -> "Connecting…"
        is Status.Offline -> "Not connected. ${status.reason}"
        is Status.Stopped -> status.reason
    }
    Small(
        text, Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp),
        if (place.state.status is Status.Stopped) palette.red else palette.muted, maxLines = 3)
}

@Composable
private fun RowScope.TabButton(tab: Tab, isChosen: Boolean, count: Int, onClick: () -> Unit) = Column(
    Modifier.weight(1f).clip(RoundedCornerShape(14.dp)).clickable(role = Role.Tab, onClick = onClick)
        .padding(vertical = 4.dp),
    Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally,
) {
    val color = if (isChosen) palette.text else palette.muted
    Box {
        Box(
            Modifier.background(if (isChosen) palette.bubble else Color.Transparent, RoundedCornerShape(16.dp))
                .padding(horizontal = 20.dp, vertical = 5.dp),
        ) {
            Icon(
                when (tab) {
                    Tab.NeedsYou -> Icons.inbox
                    Tab.Projects -> Icons.folder
                    Tab.Chats -> Icons.chat
                    Tab.Settings -> Icons.settings
                }, null, Modifier.size(22.dp), color)
        }
        if (count > 0) Box(Modifier.align(Alignment.TopEnd).offset(2.dp, (-4).dp)) { Badge(count) }
    }
    Words(tab.title, color = color, size = 12.sp, weight = if (isChosen) FontWeight.SemiBold else FontWeight.Normal)
}

@Composable
fun Badge(count: Int) = Box(
    Modifier.background(palette.blue, CircleShape).padding(horizontal = 6.dp), Alignment.Center,
) { Words("$count", color = palette.panel, size = 12.sp, weight = FontWeight.SemiBold) }

/** The top of a screen above the tabs, and what is below it. */
@Composable
fun Page(
    title: String, note: String, actions: @Composable RowScope.() -> Unit = {},
    content: @Composable ColumnScope.() -> Unit,
) {
    val model = place.model
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        PageTitle(title, note, { model.back() }, actions)
        ConnectionNote()
        content()
    }
}

@Composable
fun PageTitle(
    title: String, note: String, onBack: (() -> Unit)?, actions: @Composable RowScope.() -> Unit = {},
) {
    Row(
        Modifier.fillMaxWidth().padding(start = if (onBack == null) 20.dp else 4.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onBack != null) IconAction(Icons.back, "Back", onClick = onBack)
        Column(Modifier.weight(1f)) {
            Words(title, Modifier.semantics { heading() }, size = 18.sp, weight = FontWeight.SemiBold, maxLines = 1)
            if (note.isNotEmpty()) Small(note, maxLines = 1)
        }
        actions()
    }
    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
}

@Composable
private fun Dialogs(model: AppModel) {
    val offered = model.offeredLink
    if (offered != null) PairDialog(model, offered)
    model.confirmation?.let { question ->
        AlertDialog(
            onDismissRequest = { model.confirmation = null },
            title = { Words(question.title, size = 20.sp, weight = FontWeight.SemiBold) },
            text = { Words(question.text, color = palette.muted) },
            confirmButton = {
                TextButton({
                    model.confirmation = null
                    question.run()
                }) { Words(question.button, weight = FontWeight.SemiBold) }
            },
            dismissButton = { TextButton({ model.confirmation = null }) { Words("Cancel") } })
    }
    model.alert?.let { text ->
        AlertDialog(
            onDismissRequest = { model.alert = null },
            text = { Words(text) },
            confirmButton = { TextButton({ model.alert = null }) { Words("OK", weight = FontWeight.SemiBold) } })
    }
}

/** Loads a chat when it comes on screen. */
@Composable
fun KeepLoaded(chatId: String) {
    val session = place.session
    LaunchedEffect(session, chatId) { session.open(chatId) }
}
