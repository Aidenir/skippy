package skipper.app.ui

import android.content.Context
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import skipper.app.AppModel
import skipper.protocol.PairingLink

/** What the server calls this phone in its list of devices. */
private fun deviceName(context: Context): String =
    Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)?.ifBlank { null } ?: Build.MODEL

/** Connects the phone to a server, with a link that the server made. */
@Composable
fun PairScreen(model: AppModel, canGoBack: Boolean) = Column(Modifier.fillMaxSize().safeDrawingPadding()) {
    val context = LocalContext.current
    // Not kept when Android ends the app, because the code in it is a secret for a while.
    var text by remember { mutableStateOf("") }
    fun pair(link: String) {
        val parsed = PairingLink.parse(link)
        if (parsed == null) model.alert = "That is not a pairing link." else model.startPairing(parsed, deviceName(context))
    }
    val scanner = rememberLauncherForActivityResult(ScanContract()) { result -> result.contents?.let(::pair) }
    if (canGoBack) PageTitle("Pair a server", "", { model.back() })
    Column(
        Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(24.dp), Arrangement.spacedBy(18.dp),
    ) {
        if (!canGoBack) Words("Connect to your server", size = 26.sp, weight = FontWeight.SemiBold)
        Words(
            "Skipper’s server runs your agents, on your Mac or on another machine. Run this there, and scan the code it shows:",
            color = palette.muted)
        Words(
            "~/.skipper/current/skipper-server pair --qr",
            Modifier.fillMaxWidth().background(palette.code, RoundedCornerShape(10.dp)).padding(14.dp), size = 14.sp,
            mono = true)
        Small("The phone has to reach that machine, for example through Tailscale. The code works once, for five minutes.")
        MainButton(if (model.isPairing) "Pairing…" else "Scan the code", Modifier.fillMaxWidth(), !model.isPairing) {
            scanner.launch(
                ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setBeepEnabled(false)
                    .setOrientationLocked(false).setPrompt("Point it at the code from the server"))
        }
        Field(
            text, { text = it }, "Or paste the pairing link", Modifier.fillMaxWidth(),
            options = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri))
        if (text.isNotBlank()) {
            OtherButton("Pair", Modifier.fillMaxWidth(), !model.isPairing) { pair(text) }
        }
    }
}

/** Any web page can offer a link, so the user has to say yes first. */
@Composable
fun PairDialog(model: AppModel, link: PairingLink) {
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = { model.offeredLink = null },
        title = { Words("Pair with ${link.address}?", size = 20.sp, weight = FontWeight.SemiBold) },
        text = { Words("Only say yes if you just made this link on your own server.", color = palette.muted) },
        confirmButton = {
            TextButton({
                model.offeredLink = null
                model.startPairing(link, deviceName(context))
            }) { Words("Pair", weight = FontWeight.SemiBold) }
        },
        dismissButton = { TextButton({ model.offeredLink = null }) { Words("Cancel") } })
}
