package skipper.app.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import skipper.protocol.AgentId

/** The same colors as the Mac app. */
@Immutable
data class Palette(
    val isDark: Boolean,
    val panel: Color, val sidebar: Color, val card: Color, val bubble: Color, val code: Color,
    val line: Color, val strongLine: Color, val track: Color,
    val text: Color, val muted: Color,
    val green: Color, val blue: Color, val yellow: Color, val orange: Color, val purple: Color, val red: Color,
    val claude: Color, val codex: Color, val openCode: Color, val pi: Color,
    val otherAgent: Color,
) {
    /** Each agent keeps one color everywhere. */
    fun agent(id: AgentId) = when (id) {
        "claude" -> claude
        "codex" -> codex
        "opencode" -> openCode
        "pi" -> pi
        else -> otherAgent
    }
}

private val dark = Palette(
    isDark = true,
    panel = Color(0xff1c1917), sidebar = Color(0xff231f1d), card = Color(0xff292524),
    bubble = Color(0xff3c3835), code = Color(0xff151210),
    line = Color.White.copy(alpha = 0.10f), strongLine = Color.White.copy(alpha = 0.20f),
    track = Color.White.copy(alpha = 0.14f),
    text = Color(0xfffafaf9), muted = Color(0xffb5afa9),
    green = Color(0xff34d399), blue = Color(0xff7db4fb), yellow = Color(0xfffbbf24),
    orange = Color(0xfffb923c), purple = Color(0xffb79bfa), red = Color(0xfff87171),
    claude = Color(0xfff0885a), codex = Color(0xff6ea8fe), openCode = Color(0xfff0a3e0),
    pi = Color(0xff5fd6cb),
    otherAgent = Color(0xffc4b5fd),
)

private val light = Palette(
    isDark = false,
    panel = Color(0xfffefdfc), sidebar = Color(0xfff5f2ee), card = Color(0xfff7f4f1),
    bubble = Color(0xffeae4de), code = Color(0xffece7e2),
    line = Color.Black.copy(alpha = 0.10f), strongLine = Color.Black.copy(alpha = 0.20f),
    track = Color.Black.copy(alpha = 0.14f),
    text = Color(0xff1c1917), muted = Color(0xff655e58),
    green = Color(0xff047857), blue = Color(0xff1d5fd1), yellow = Color(0xff946200),
    orange = Color(0xffb9430b), purple = Color(0xff6d3fd6), red = Color(0xffc02222),
    claude = Color(0xffb84f22), codex = Color(0xff1f62cc), openCode = Color(0xffa3218e),
    pi = Color(0xff0b6e69),
    otherAgent = Color(0xff6b46c1),
)

private val LocalPalette = staticCompositionLocalOf { dark }

val palette: Palette @Composable get() = LocalPalette.current

@Composable
fun SkipperTheme(isDark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val colors = if (isDark) dark else light
    val base = if (isDark) darkColorScheme() else lightColorScheme()
    // For the few parts that come from Material as they are, such as menus and dialogs.
    val scheme = base.copy(
        primary = colors.text, onPrimary = colors.panel,
        background = colors.panel, onBackground = colors.text,
        surface = colors.panel, onSurface = colors.text, onSurfaceVariant = colors.muted,
        surfaceContainerLowest = colors.panel, surfaceContainerLow = colors.sidebar,
        surfaceContainer = colors.card, surfaceContainerHigh = colors.card,
        surfaceContainerHighest = colors.bubble,
        outline = colors.muted, outlineVariant = colors.line, error = colors.red,
    )
    CompositionLocalProvider(LocalPalette provides colors) { MaterialTheme(scheme, content = content) }
}
