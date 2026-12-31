package skipper.core

/** A block of an agent's message. Inline styles stay in the text. */
sealed interface MarkdownBlock {
    data class Paragraph(val text: String) : MarkdownBlock
    data class Heading(val level: Int, val text: String) : MarkdownBlock
    data class ListItem(val marker: String, val depth: Int, val text: String) : MarkdownBlock
    data class Quote(val text: String) : MarkdownBlock
    data class Code(val text: String) : MarkdownBlock
    /** Every row has as many cells as the header. */
    data class Table(val header: List<String>, val rows: List<List<String>>) : MarkdownBlock
    data object Rule : MarkdownBlock
}

private val heading = Regex("^(#{1,6})\\s+(.*)$")
private val bullet = Regex("^[-*+]\\s+(.*)$")
private val numbered = Regex("^(\\d{1,9})[.)]\\s+(.*)$")
private val rule = Regex("^([-*_])(\\s*\\1){2,}\\s*$")
private val fence = Regex("^(`{3,}|~{3,}).*$")
private val divider = Regex("^:?-+:?$")

/** Splits text into blocks. An unfinished message works too, so it can be used while streaming. */
fun markdownBlocks(text: String): List<MarkdownBlock> {
    val blocks = mutableListOf<MarkdownBlock>()
    val paragraph = mutableListOf<String>()
    fun closeParagraph() {
        if (paragraph.isNotEmpty()) blocks += MarkdownBlock.Paragraph(paragraph.joinToString("\n"))
        paragraph.clear()
    }

    val lines = text.split('\n')
    var next = 0
    while (next < lines.size) {
        val line = lines[next++]
        val content = line.trimStart()
        val open = fence.find(content)?.groupValues?.get(1)
        if (open != null) {
            closeParagraph()
            val code = mutableListOf<String>()
            while (next < lines.size) {
                val inside = lines[next++]
                val end = inside.trim()
                if (end.startsWith(open) && end.all { it == open.first() }) break
                code += inside
            }
            blocks += MarkdownBlock.Code(code.joinToString("\n"))
            continue
        }
        val header = tableHeader(content, lines.getOrNull(next))
        if (header != null) {
            closeParagraph()
            next += 1
            val rows = mutableListOf<List<String>>()
            while (next < lines.size && '|' in lines[next]) {
                val cells = tableCells(lines[next++])
                rows += header.indices.map { cells.getOrElse(it) { "" } }
            }
            blocks += MarkdownBlock.Table(header, rows)
            continue
        }
        val block = when {
            content.isEmpty() -> null
            rule.matches(content) -> MarkdownBlock.Rule
            else -> singleLine(content, (line.length - content.length) / 2)
        }
        if (block != null || content.isEmpty()) closeParagraph()
        if (block != null) blocks += block else if (content.isNotEmpty()) paragraph += content
    }
    closeParagraph()
    return blocks
}

private fun singleLine(content: String, depth: Int): MarkdownBlock? {
    heading.find(content)?.let { return MarkdownBlock.Heading(it.groupValues[1].length, it.groupValues[2].trim()) }
    bullet.find(content)?.let { return MarkdownBlock.ListItem("•", depth, it.groupValues[1].trim()) }
    numbered.find(content)?.let {
        return MarkdownBlock.ListItem("${it.groupValues[1]}.", depth, it.groupValues[2].trim())
    }
    return if (content.startsWith(">")) MarkdownBlock.Quote(content.drop(1).trim()) else null
}

/** The cells of a line, if the line below it makes it the header of a table. */
private fun tableHeader(line: String, below: String?): List<String>? {
    if ('|' !in line || below == null || '-' !in below) return null
    val cells = tableCells(line)
    val marks = tableCells(below)
    return cells.takeIf { marks.size == cells.size && marks.all(divider::matches) }
}

/** Splits at each bar that has no backslash before it. */
private fun tableCells(line: String): List<String> =
    line.trim().removePrefix("|").let { if (it.endsWith("|") && !it.endsWith("\\|")) it.dropLast(1) else it }
        .split(Regex("(?<!\\\\)\\|")).map { it.replace("\\|", "|").trim() }

/** A piece of text with one style. */
data class Span(
    val text: String, val bold: Boolean = false, val italic: Boolean = false, val code: Boolean = false,
    val link: String? = null,
)

private val inline = Regex(
    "`([^`]+)`|\\*\\*(.+?)\\*\\*|\\*([^*\\s][^*]*?)\\*|\\[([^\\]]+)]\\((https?://[^)\\s]+)\\)|(https?://[^\\s<>)\"]+)")

/** Bold, italic, code and links to web pages. No other link opens, because an agent could use one. */
fun markdownSpans(text: String): List<Span> {
    val spans = mutableListOf<Span>()
    var end = 0
    for (match in inline.findAll(text)) {
        if (match.range.first > end) spans += Span(text.substring(end, match.range.first))
        val (code, bold, italic, name, target, address) = match.destructured
        when {
            code.isNotEmpty() -> spans += Span(code, code = true)
            bold.isNotEmpty() -> spans += markdownSpans(bold).map { it.copy(bold = true) }
            italic.isNotEmpty() -> spans += markdownSpans(italic).map { it.copy(italic = true) }
            name.isNotEmpty() -> spans += Span(name, link = target)
            else -> address.trimEnd('.', ',', ':', ';').let {
                spans += Span(it, link = it)
                if (it.length < address.length) spans += Span(address.substring(it.length))
            }
        }
        end = match.range.last + 1
    }
    if (end < text.length) spans += Span(text.substring(end))
    return spans
}
