package skipper.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import skipper.app.ui.Root
import skipper.protocol.PairingLink

class MainActivity : ComponentActivity() {
    private val app get() = application as SkipperApplication

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Not again when Android makes the screen anew.
        if (savedInstanceState == null) handle(intent)
        setContent {
            Root(app.model)
            Background()
        }
    }

    /** Starts or stops the service, and asks once to be allowed to tell about news. */
    @Composable
    private fun Background() {
        val saved = app.model.saved
        val staysConnected = saved.background && saved.servers.isNotEmpty()
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
        LaunchedEffect(staysConnected) {
            if (app.isVisible) app.updateService()
            if (staysConnected && Build.VERSION.SDK_INT >= 33 &&
                checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onStart() {
        super.onStart()
        app.becameVisible()
        app.notifier.clear()
    }

    override fun onStop() {
        super.onStop()
        app.becameHidden()
    }

    private fun handle(intent: Intent) {
        val serverId = intent.getStringExtra(Notifier.EXTRA_SERVER)
        if (serverId != null) {
            app.model.openFromOutside(serverId, intent.getStringExtra(Notifier.EXTRA_CHAT))
        } else if (intent.action == Intent.ACTION_VIEW) {
            // Any web page can offer a link, so nothing happens before the user agrees.
            app.model.offeredLink = PairingLink.parse(intent.dataString.orEmpty())
            if (app.model.offeredLink == null) app.model.alert = "That is not a valid pairing link."
        }
    }
}
