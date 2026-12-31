package skipper.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/** Drawn with one line, on a square of 24. */
object Icons {
    private const val CIRCLE = "M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0"

    val back = icon("M15 5l-7 7l7 7")
    val down = icon("M6 9l6 6l6 -6")
    val right = icon("M9 6l6 6l-6 6")
    val plus = icon("M12 5v14M5 12h14")
    val more = icon("M12 5v.01M12 12v.01M12 19v.01", 2.6f)
    val send = icon("M12 19V5M6 11l6 -6l6 6", 2.2f)
    val stop = icon("M7 7h10v10h-10z", 3f)
    val clip = icon("M20 11.5l-8 8a5 5 0 0 1 -7 -7l8.5 -8.5a3.3 3.3 0 0 1 4.7 4.7L9.8 17")
    val cross = icon("M6 6l12 12M18 6l-12 12")
    val circle = icon(CIRCLE)
    val check = icon("M6 12.5l4 4l8 -9", 2.6f)
    val checkCircle = icon("$CIRCLE M8 12.3l2.8 2.8l5.4 -5.8")
    val crossCircle = icon("$CIRCLE M9 9l6 6M15 9l-6 6")
    val pauseCircle = icon("$CIRCLE M10 9v6M14 9v6")
    val question = icon("M9.3 9.3a2.8 2.8 0 1 1 4.7 2.2c-1.2 .9 -2 1.3 -2 2.6M12 17.2v.01", 2.2f)
    val warning = icon("M12 4l9 16h-18zM12 10v4.5M12 17.3v.01")
    val pullRequest = icon(
        "M6 8.5v7M4 6a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0 -4.400 0M4 18a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0 -4.400 0" +
            "M15.600 18a2.200 2.200 0 1 0 4.400 0a2.200 2.200 0 1 0 -4.400 0M17.800 15.500v-6a3.500 3.500 0 0 0 -3.500 -3.500h-2.500M14 3.500l-2.500 2.500l2.500 2.500")
    val inbox = icon("M4 13l2.5 -8h11L20 13v6H4zM4 13h5l1 2.5h4l1 -2.500h5")
    val folder = icon("M3.500 6h6l2 2.500h9V19h-17z")
    val chat = icon("M4 5h16v11H10l-5 4v-4H4z")
    val settings = icon("M4 7h9M17 7h3M4 17h3M11 17h9M13 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M7 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0")
    val terminal = icon("M4 6h16v12h-16zM7.500 10l2.500 2l-2.500 2M12.500 14.500h4")
    val people = icon("M9 11a3 3 0 1 0 0 -6a3 3 0 0 0 0 6M3.500 19c0 -3 2.500 -5 5.500 -5s5.500 2 5.500 5M15.500 5.300a3 3 0 0 1 0 5.400M17 14.400c2 .6 3.500 2.300 3.500 4.600")
    val tools = icon("M14.500 6.500a4 4 0 0 1 5 -2.300l-2.500 2.500l.8 2.300l2.300 .8l0 0a4 4 0 0 1 -5.600 1.700L8 18a2 2 0 0 1 -3 -3l6.500 -6.500a4 4 0 0 1 3 -2")
    val pin = icon("M9 4h6l-1 6l3 3.500h-10l3 -3.500zM12 13.500v6.500")

    private fun icon(path: String, width: Float = 1.8f): ImageVector =
        ImageVector.Builder(defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f)
            .addPath(
                addPathNodes(path), stroke = SolidColor(Color.Black), strokeLineWidth = width,
                strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round)
            .build()
}
