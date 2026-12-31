import Foundation

/// A block of an agent's message. Inline styles stay in the text.
public enum MarkdownBlock: Equatable, Sendable {
    case paragraph(String)
    case heading(level: Int, String)
    case listItem(marker: String, depth: Int, String)
    case quote(String)
    case code(language: String, String)
    /// Every row has as many cells as the header.
    case table(header: [String], rows: [[String]])
    case rule
}

/// Splits text into blocks. An unfinished message works too, so it can be used while streaming.
public func markdownBlocks(_ text: String) -> [MarkdownBlock] {
    var blocks: [MarkdownBlock] = []
    var paragraph: [Substring] = []
    var code: (fence: Substring, language: String, lines: [Substring])?

    func closeParagraph() {
        if !paragraph.isEmpty {
            blocks.append(.paragraph(paragraph.joined(separator: "\n")))
        }
        paragraph = []
    }

    let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
    var next = 0
    while next < lines.count {
        let line = lines[next]
        next += 1
        let content = line.drop { $0 == " " || $0 == "\t" }
        if let open = code {
            let closes =
                content.hasPrefix(open.fence)
                && content.allSatisfy { $0 == open.fence.first || $0.isWhitespace }
            if closes {
                blocks.append(.code(language: open.language, open.lines.joined(separator: "\n")))
                code = nil
            } else {
                code?.lines.append(line)
            }
            continue
        }
        if let header = tableHeader(content, above: next < lines.count ? lines[next] : nil) {
            closeParagraph()
            next += 1
            var rows: [[String]] = []
            while next < lines.count, lines[next].contains("|") {
                let cells = tableCells(lines[next])
                rows.append(header.indices.map { $0 < cells.count ? cells[$0] : "" })
                next += 1
            }
            blocks.append(.table(header: header, rows: rows))
            continue
        }
        let indent = line.count - content.count
        if let fence = openingFence(content) {
            closeParagraph()
            let language = content.dropFirst(fence.count).trimmingCharacters(in: .whitespaces)
            code = (fence, language, [])
        } else if content.isEmpty {
            closeParagraph()
        } else if let block = singleLineBlock(content, indent: indent) {
            closeParagraph()
            blocks.append(block)
        } else {
            paragraph.append(content)
        }
    }
    closeParagraph()
    if let open = code {
        blocks.append(.code(language: open.language, open.lines.joined(separator: "\n")))
    }
    return blocks
}

/// The cells of a line, if the line below it makes it the header of a table.
private func tableHeader(_ line: Substring, above below: Substring?) -> [String]? {
    guard line.contains("|"), let below, below.contains("-") else { return nil }
    let cells = tableCells(line)
    let marks = tableCells(below)
    let isDivider = marks.allSatisfy { mark in
        mark.contains("-") && mark.allSatisfy { $0 == "-" || $0 == ":" }
    }
    return isDivider && marks.count == cells.count ? cells : nil
}

/// Splits at each bar that has no backslash before it.
private func tableCells(_ line: Substring) -> [String] {
    var text = line.trimmingCharacters(in: .whitespaces)
    if text.hasPrefix("|") { text.removeFirst() }
    if text.hasSuffix("|"), !text.hasSuffix("\\|") { text.removeLast() }
    var cells = [""]
    var isEscaped = false
    for character in text {
        if character == "|", !isEscaped {
            cells.append("")
        } else {
            if character == "|" { cells[cells.count - 1].removeLast() }
            cells[cells.count - 1].append(character)
        }
        isEscaped = character == "\\" && !isEscaped
    }
    return cells.map { $0.trimmingCharacters(in: .whitespaces) }
}

private func openingFence(_ line: Substring) -> Substring? {
    guard let mark = line.first, mark == "`" || mark == "~" else { return nil }
    let fence = line.prefix { $0 == mark }
    return fence.count >= 3 ? fence : nil
}

private func singleLineBlock(_ line: Substring, indent: Int) -> MarkdownBlock? {
    let hashes = line.prefix { $0 == "#" }.count
    if (1...6).contains(hashes), line.dropFirst(hashes).first == " " {
        let text = line.dropFirst(hashes).trimmingCharacters(in: .whitespaces)
        return .heading(level: hashes, text)
    }
    if line.first == ">" {
        return .quote(line.dropFirst().trimmingCharacters(in: .whitespaces))
    }
    let marks = line.filter { !$0.isWhitespace }
    if marks.count >= 3, let mark = marks.first, "-*_".contains(mark),
        marks.allSatisfy({ $0 == mark })
    {
        return .rule
    }
    if let mark = line.first, "-*+".contains(mark), line.dropFirst().first == " " {
        let text = line.dropFirst(2).trimmingCharacters(in: .whitespaces)
        return .listItem(marker: "•", depth: indent / 2, text)
    }
    let digits = line.prefix { $0.isASCII && $0.isNumber }
    let rest = line.dropFirst(digits.count)
    if (1...9).contains(digits.count), rest.hasPrefix(". ") || rest.hasPrefix(") ") {
        let text = rest.dropFirst(2).trimmingCharacters(in: .whitespaces)
        return .listItem(marker: "\(digits).", depth: indent / 2, text)
    }
    return nil
}
