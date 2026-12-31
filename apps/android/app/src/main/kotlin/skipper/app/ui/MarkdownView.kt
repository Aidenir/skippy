package skipper.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import skipper.core.MarkdownBlock
import skipper.core.markdownBlocks
import skipper.core.markdownSpans

@Composable
fun MarkdownView(text: String, color: Color = palette.text) {
    val blocks = remember(text) { markdownBlocks(text) }
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (block in blocks) BlockView(block, color)
        }
    }
}

@Composable
private fun BlockView(block: MarkdownBlock, color: Color) {
    when (block) {
        is MarkdownBlock.Paragraph -> Styled(block.text, color)
        is MarkdownBlock.Heading ->
            Styled(block.text, color, if (block.level <= 2) 19.sp else 17.sp, FontWeight.SemiBold)
        is MarkdownBlock.ListItem -> Row(
            Modifier.padding(start = 16.dp * block.depth.coerceAtMost(4)), Arrangement.spacedBy(8.dp),
        ) {
            Words(block.marker, Modifier.widthIn(min = 14.dp), palette.muted)
            Styled(block.text, color)
        }
        is MarkdownBlock.Quote -> Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Words("“", color = palette.muted)
            Styled(block.text, palette.muted)
        }
        is MarkdownBlock.Code -> CodeView(block.text)
        is MarkdownBlock.Table -> TableView(block)
        MarkdownBlock.Rule -> Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
    }
}

@Composable
private fun Styled(
    text: String, color: Color, size: TextUnit = 16.sp, weight: FontWeight = FontWeight.Normal,
) {
    val colors = palette
    val styled = remember(text, colors) {
        buildAnnotatedString {
            for (span in markdownSpans(text)) {
                val style = SpanStyle(
                    fontWeight = if (span.bold) FontWeight.SemiBold else null,
                    fontStyle = if (span.italic) FontStyle.Italic else null,
                    fontFamily = if (span.code) FontFamily.Monospace else null,
                    fontSize = if (span.code) size * 0.9f else TextUnit.Unspecified,
                    background = if (span.code) colors.track else Color.Unspecified)
                val link = span.link
                if (link == null) withStyle(style) { append(span.text) } else {
                    val look = TextLinkStyles(SpanStyle(colors.blue, textDecoration = TextDecoration.Underline))
                    withLink(LinkAnnotation.Url(link, look)) { withStyle(style) { append(span.text) } }
                }
            }
        }
    }
    Text(styled, color = color, fontSize = size, fontWeight = weight, lineHeight = size * 1.45f, letterSpacing = 0.sp)
}

/** More than this makes the app slow, and nobody reads it here. */
private const val MOST_CODE = 20_000

@Composable
fun CodeView(text: String) = Box(
    Modifier.fillMaxWidth().background(palette.code, RoundedCornerShape(10.dp))
        .border(1.dp, palette.line, RoundedCornerShape(10.dp)).horizontalScroll(rememberScrollState()),
) {
    Text(
        if (text.length > MOST_CODE) "…" + text.takeLast(MOST_CODE) else text, Modifier.padding(12.dp),
        palette.text, fontSize = 13.sp, lineHeight = 19.sp, fontFamily = FontFamily.Monospace, softWrap = false)
}

@Composable
private fun TableView(table: MarkdownBlock.Table) = Row(
    Modifier.horizontalScroll(rememberScrollState()).border(1.dp, palette.line, RoundedCornerShape(10.dp)),
) {
    for ((column, title) in table.header.withIndex()) {
        // One width for the whole column, so that the rows line up.
        val longest = maxOf(title.length, table.rows.maxOfOrNull { it[column].length } ?: 0)
        Column(Modifier.width((longest * 8 + 24).coerceIn(56, 240).dp)) {
            Cell(title, FontWeight.SemiBold)
            for (row in table.rows) Cell(row[column], FontWeight.Normal)
        }
    }
}

@Composable
private fun Cell(text: String, weight: FontWeight) = Text(
    text, Modifier.padding(horizontal = 12.dp, vertical = 8.dp), palette.text, fontSize = 14.sp, maxLines = 1,
    fontWeight = weight, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
