package skipper.app.ui

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.app.Confirmation
import skipper.core.Status
import skipper.core.summary
import skipper.protocol.*

/** What the server connects to. Each server has its own sign-ins. */
@Composable
fun Connections() {
    val here = place
    val model = here.model
    val linear = here.overview.services[ServiceId.Linear]
    val gitHub = here.overview.services[ServiceId.GitHub]
    GroupTitle("Connections of ${here.session.server.name}")
    if (linear?.state is ServiceState.Connected) {
        ServiceRow("Linear", linear) {
            LinkText("Disconnect", palette.red) {
                model.confirmation = Confirmation(
                    "Disconnect Linear?", "The server forgets the key. Trips keep their tasks.", "Disconnect",
                ) { model.perform(Command.DisconnectLinear) }
            }
        }
    } else {
        ServiceRow("Linear", linear)
        LinearKey()
    }
    ServiceRow("GitHub", gitHub)
    if (gitHub?.state !is ServiceState.Connected) {
        Small(
            "Sign in on the server with “gh auth login”. Skipper uses GitHub’s own program, gh.",
            Modifier.padding(horizontal = 20.dp))
    }
}

@Composable
private fun ServiceRow(name: String, service: Service?, end: @Composable () -> Unit = {}) = Row(
    Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp),
    Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f)) {
        Words(name)
        val state = service?.state ?: ServiceState.Unknown
        Small(listOfNotNull(state.summary, service?.account).joinToString(" · "))
    }
    end()
}

@Composable
private fun LinearKey() {
    val here = place
    // Not kept when Android ends the app, because that would write it to the phone.
    val key = remember { TextFieldState() }
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(10.dp)) {
        BasicSecureTextField(
            key, Modifier.semantics { contentDescription = "Linear API key" },
            textStyle = TextStyle(palette.text, 16.sp), cursorBrush = SolidColor(palette.text),
            decorator = { inner ->
                Box(
                    Modifier.fillMaxWidth().border(1.dp, palette.strongLine, RoundedCornerShape(14.dp))
                        .padding(16.dp, 14.dp)) {
                    if (key.text.isEmpty()) Words("Paste an API key", color = palette.muted)
                    inner()
                }
            })
        OtherButton("Connect", Modifier.fillMaxWidth(), key.text.isNotBlank() && here.state.status == Status.Online) {
            val text = key.text.toString().trim()
            key.clearText()
            here.model.perform(Command.ConnectLinear(ConnectLinear(text)))
        }
        Small(
            "Make a personal API key in Linear, under Settings, Security & access. It stays on the server and is " +
                "never sent back.")
    }
}
