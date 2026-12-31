package skipper.app.ui

import android.annotation.SuppressLint
import android.content.Intent
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import skipper.app.Confirmation
import skipper.app.Look
import skipper.app.Screen
import skipper.core.SavedServer

@Composable
fun SettingsTab() {
    val here = place
    val model = here.model
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        GroupTitle("Servers")
        for (server in model.saved.servers) ServerRow(server)
        ListRow("Pair another server", hasMarkColumn = false) { model.open(Screen.PairServer) }
        Connections()
        StandingAnswerList(here.overview.otherStandingAnswers)
        GroupTitle("Notifications")
        SwitchRow(
            "Stay connected in the background",
            "Tells you when an agent needs you. Android shows a small note for as long as it is on.",
            model.saved.background) { isOn -> model.edit { it.copy(background = isOn) } }
        if (model.saved.background) {
            SwitchRow("Also when an agent is done", null, model.saved.tellsFinished) { isOn ->
                model.edit { it.copy(tellsFinished = isOn) }
            }
            BatteryRow()
        }
        val context = LocalContext.current
        ListRow("Sounds and permission", "In Android’s settings", hasMarkColumn = false) {
            context.startActivity(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName))
        }
        GroupTitle("Look")
        for (look in Look.entries) Option(look.title, model.saved.look == look) { model.edit { it.copy(look = look) } }
        here.state.serverVersion?.let { Small("Server version $it", Modifier.padding(20.dp)) }
    }
}

@Composable
private fun ServerRow(server: SavedServer) {
    val model = place.model
    ListRow(
        server.name, if (server.id in model.sessions) server.address else "Its key is gone. Pair it again.",
        hasMarkColumn = false,
        end = {
            LinkText("Remove", palette.red) {
                model.confirmation = Confirmation(
                    "Remove ${server.name}?",
                    "This phone forgets the server. Its trips and chats stay as they are. To come back, pair it again.",
                    "Remove",
                ) { model.forget(server) }
            }
        }) { model.choose(server) }
}

/** Without this the phone cuts the connection while it sleeps. */
@SuppressLint("BatteryLife")
@Composable
private fun BatteryRow() {
    // Missing in a preview, and in a test without an activity.
    if (LocalActivityResultRegistryOwner.current == null) return
    val context = LocalContext.current
    val power = remember { context.getSystemService(PowerManager::class.java) }
    var isAllowed by remember { mutableStateOf(power.isIgnoringBatteryOptimizations(context.packageName)) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        isAllowed = power.isIgnoringBatteryOptimizations(context.packageName)
    }
    if (isAllowed) return
    ListRow(
        "Allow it while the phone sleeps", "Without this, news can come late when the phone lies still.",
        hasMarkColumn = false) {
        launcher.launch(
            Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, "package:${context.packageName}".toUri()))
    }
}
