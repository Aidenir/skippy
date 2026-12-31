package skipper.app.ui

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.protocol.ChatStatus
import skipper.protocol.TaskStatus

/** Text in the app's own sizes. */
@Composable
fun Words(
    text: String, modifier: Modifier = Modifier, color: Color = palette.text, size: TextUnit = 16.sp,
    weight: FontWeight = FontWeight.Normal, mono: Boolean = false, maxLines: Int = Int.MAX_VALUE,
) = Text(
    text, modifier, color, fontSize = size, fontWeight = weight, lineHeight = size * 1.4f, letterSpacing = 0.sp,
    maxLines = maxLines,
    fontFamily = if (mono) FontFamily.Monospace else null, overflow = TextOverflow.Ellipsis)

@Composable
fun Small(text: String, modifier: Modifier = Modifier, color: Color = palette.muted, maxLines: Int = Int.MAX_VALUE) =
    Words(text, modifier, color, 14.sp, maxLines = maxLines)

@Composable
fun GroupTitle(text: String, modifier: Modifier = Modifier, note: String = "") = Row(
    modifier.padding(start = 20.dp, end = 20.dp, top = 20.dp, bottom = 6.dp).semantics { heading() },
    Arrangement.spacedBy(8.dp),
) {
    Words(text, color = palette.muted, size = 14.sp, weight = FontWeight.SemiBold)
    if (note.isNotEmpty()) Small(note)
}

@Composable
fun MainButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    AppButton(text, palette.text, palette.panel, null, modifier, enabled, onClick)

@Composable
fun OtherButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    AppButton(text, Color.Transparent, palette.text, BorderStroke(1.dp, palette.strongLine), modifier, enabled, onClick)

@Composable
private fun AppButton(
    text: String, background: Color, color: Color, border: BorderStroke?, modifier: Modifier, enabled: Boolean,
    onClick: () -> Unit,
) = Surface(
    onClick, modifier.defaultMinSize(minHeight = 48.dp).alpha(if (enabled) 1f else 0.4f), enabled,
    RoundedCornerShape(12.dp), background, color, border = border,
) {
    Box(contentAlignment = Alignment.Center) {
        Text(
            text, Modifier.padding(horizontal = 16.dp, vertical = 12.dp), fontSize = 15.sp, lineHeight = 20.sp, letterSpacing = 0.sp,
            fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    }
}

/** Two answers beside each other, or below each other when their words are long. */
@Composable
fun Buttons(labels: List<String>, enabled: Boolean = true, main: Int? = 0, onClick: (Int) -> Unit) {
    @Composable
    fun one(index: Int, modifier: Modifier) =
        if (index == main) MainButton(labels[index], modifier, enabled) { onClick(index) }
        else OtherButton(labels[index], modifier, enabled) { onClick(index) }
    if (labels.size <= 2 && labels.all { it.length <= 16 }) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            for (index in labels.indices) one(index, Modifier.weight(1f))
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (index in labels.indices) one(index, Modifier.fillMaxWidth())
        }
    }
}

@Composable
fun IconAction(
    icon: ImageVector, label: String, color: Color = palette.text, enabled: Boolean = true, onClick: () -> Unit,
) = IconButton(onClick, Modifier.size(48.dp), enabled) {
    Icon(icon, label, Modifier.size(22.dp).alpha(if (enabled) 1f else 0.4f), color)
}

@Composable
fun Card(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) = Column(
    modifier.fillMaxWidth().background(palette.card, RoundedCornerShape(16.dp))
        .border(1.dp, palette.line, RoundedCornerShape(16.dp)).padding(16.dp),
    Arrangement.spacedBy(12.dp), content = content)

@Composable
fun Dot(color: Color) = Box(Modifier.size(7.dp).background(color, CircleShape))

/** A row that opens something. */
@Composable
fun ListRow(
    title: String, note: String? = null, mark: Mark? = null, agent: Color? = null, indent: Dp = 0.dp,
    hasMarkColumn: Boolean = true, end: @Composable RowScope.() -> Unit = {}, onClick: () -> Unit,
) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 60.dp)
        .padding(start = 20.dp + indent, end = 20.dp, top = 8.dp, bottom = 8.dp),
    Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
) {
    if (mark != null) StatusIcon(mark) else if (hasMarkColumn) Spacer(Modifier.width(20.dp))
    Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
        Words(title, maxLines = 2)
        if (note != null) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (agent != null) Dot(agent)
                Small(note, maxLines = 2)
            }
        }
    }
    end()
}

/** The user's own writing. */
@Composable
fun Field(
    text: String, onChange: (String) -> Unit, hint: String, modifier: Modifier = Modifier, minLines: Int = 1,
    maxLines: Int = 1, boxed: Boolean = true, options: KeyboardOptions = KeyboardOptions.Default,
    /** Only for what has to know about the cursor. It starts with [text]. */
    state: TextFieldState = remember { TextFieldState(text) },
) {
    val box = if (!boxed) Modifier else Modifier.border(1.dp, palette.strongLine, RoundedCornerShape(14.dp))
        .padding(PaddingValues(16.dp, 14.dp))
    val known by rememberUpdatedState(text)
    val report by rememberUpdatedState(onChange)
    var last by remember { mutableStateOf(text) }
    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }.collect {
            last = it
            if (it != known) report(it)
        }
    }
    LaunchedEffect(text) {
        // Emptied from outside, such as after sending. Any other text comes from the field itself, and
        // so does this if the user removed it. They can be typing again by now.
        if (text.isEmpty() && last.isNotEmpty()) state.clearText()
    }
    BasicTextField(
        state, modifier.semantics { contentDescription = hint },
        textStyle = TextStyle(palette.text, 16.sp, lineHeight = 22.sp), cursorBrush = SolidColor(palette.text),
        lineLimits = if (maxLines == 1) TextFieldLineLimits.SingleLine else TextFieldLineLimits.MultiLine(minLines, maxLines),
        keyboardOptions = options,
        decorator = { inner ->
            Box(box.fillMaxWidth()) {
                if (state.text.isEmpty()) Words(hint, color = palette.muted)
                inner()
            }
        })
}

/** A state the user can tell apart by shape as well as by color. */
enum class Mark(val label: String) {
    Working("Working"), NeedsYou("Needs you"), Ready("Ready to merge"), Paused("Paused"), InReview("In review"),
    Waiting("Not started"), Done("Done"), Canceled("Canceled"), Failed("Failed")
}

val ChatStatus.mark get() = when (this) {
    ChatStatus.Idle -> null
    ChatStatus.Working -> Mark.Working
    ChatStatus.NeedsYou -> Mark.NeedsYou
    ChatStatus.Failed -> Mark.Failed
}

val TaskStatus.mark get() = when (this) {
    TaskStatus.NotStarted -> Mark.Waiting
    TaskStatus.Working -> Mark.Working
    TaskStatus.NeedsYou -> Mark.NeedsYou
    TaskStatus.Paused -> Mark.Paused
    TaskStatus.InReview -> Mark.InReview
    TaskStatus.ReadyToMerge -> Mark.Ready
    TaskStatus.Done -> Mark.Done
    TaskStatus.Canceled -> Mark.Canceled
}

@Composable
fun StatusIcon(mark: Mark, size: Dp = 20.dp) {
    val modifier = Modifier.size(size).semantics { contentDescription = mark.label }
    val colors = palette
    when (mark) {
        Mark.Working -> Spinner(colors.yellow, modifier)
        Mark.Waiting -> Canvas(modifier) {
            val dash = PathEffect.dashPathEffect(floatArrayOf(this.size.width * .15f, this.size.width * .16f))
            drawCircle(colors.muted, this.size.width * .4f, style = Stroke(this.size.width * .08f, pathEffect = dash))
        }
        Mark.NeedsYou -> Icon(Icons.question, null, modifier.background(colors.blue, CircleShape), colors.panel)
        Mark.Ready -> Icon(Icons.check, null, modifier.background(colors.green, CircleShape).padding(size / 8), colors.panel)
        Mark.Done -> Icon(Icons.checkCircle, null, modifier, colors.purple)
        Mark.Paused -> Icon(Icons.pauseCircle, null, modifier, colors.muted)
        Mark.InReview -> Icon(Icons.pullRequest, null, modifier, colors.orange)
        Mark.Canceled -> Icon(Icons.crossCircle, null, modifier, colors.muted)
        Mark.Failed -> Icon(Icons.warning, null, modifier, colors.red)
    }
}

@Composable
fun Spinner(color: Color, modifier: Modifier = Modifier) {
    val turn by rememberInfiniteTransition(label = "spinner")
        .animateFloat(0f, 360f, infiniteRepeatable(tween(1200, easing = LinearEasing)), label = "turn")
    Canvas(modifier) {
        val stroke = Stroke(size.width * .09f, cap = StrokeCap.Round)
        val inset = size.width * .1f
        val area = Size(size.width - 2 * inset, size.height - 2 * inset)
        drawArc(color.copy(alpha = .3f), 0f, 360f, false, Offset(inset, inset), area, style = stroke)
        drawArc(color, turn - 90, 90f, false, Offset(inset, inset), area, style = stroke)
    }
}

/** Something that is on its way, or an empty place, in words. */
@Composable
fun Note(text: String, modifier: Modifier = Modifier) =
    Words(text, modifier.fillMaxWidth().padding(20.dp), palette.muted)

/** Two or more choices beside each other. */
@Composable
fun Choices(labels: List<String>, chosen: Int, onChoose: (Int) -> Unit) = Row(
    Modifier.fillMaxWidth().background(palette.card, RoundedCornerShape(14.dp)).padding(4.dp),
) {
    for ((index, label) in labels.withIndex()) {
        val isChosen = index == chosen
        Box(
            Modifier.weight(1f).clip(RoundedCornerShape(10.dp))
                .background(if (isChosen) palette.bubble else Color.Transparent)
                .clickable { onChoose(index) }.heightIn(min = 48.dp).padding(8.dp),
            Alignment.Center,
        ) {
            Words(
                label, color = if (isChosen) palette.text else palette.muted, size = 15.sp,
                weight = if (isChosen) FontWeight.SemiBold else FontWeight.Normal)
        }
    }
}

@Composable
fun Chip(text: String, isChosen: Boolean, dot: Color? = null, onClick: () -> Unit) = Surface(
    onClick, Modifier.defaultMinSize(minHeight = 48.dp), shape = RoundedCornerShape(12.dp),
    color = if (isChosen) palette.card else Color.Transparent,
    border = BorderStroke(1.dp, if (isChosen) palette.text else palette.strongLine),
) {
    Row(
        Modifier.padding(horizontal = 16.dp, vertical = 12.dp), Arrangement.spacedBy(8.dp),
        Alignment.CenterVertically,
    ) {
        if (dot != null) Dot(dot)
        Words(text, size = 15.sp, weight = FontWeight.Medium, maxLines = 1)
    }
}
