import SkipperCore
import SwiftUI

struct MarkdownView: View {
    let text: String

    var body: some View {
        let blocks = markdownBlocks(text)
        VStack(alignment: .leading, spacing: 10) {
            ForEach(blocks.indices, id: \.self) { view(for: blocks[$0]) }
        }
        .font(.system(size: 14))
        .lineSpacing(3)
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .environment(
            \.openURL, OpenURLAction { isWebLink($0) ? .systemAction : .discarded })
    }

    @ViewBuilder private func view(for block: MarkdownBlock) -> some View {
        switch block {
        case .paragraph(let text): Text(inline(text))
        case .heading(let level, let text):
            Text(inline(text)).font(.system(size: level == 1 ? 18 : 15, weight: .semibold))
        case .listItem(let marker, let depth, let text):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(marker).foregroundStyle(Theme.muted)
                Text(inline(text))
            }
            .padding(.leading, 6 + 16 * CGFloat(min(depth, 6)))
        case .quote(let text):
            Text(inline(text))
                .foregroundStyle(Theme.muted)
                .padding(.leading, 12)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Theme.strongLine).frame(width: 2)
                }
        case .code(_, let text): CodeView(text: text)
        case .rule: Rectangle().fill(Theme.line).frame(height: 1)
        }
    }

    private func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace,
            failurePolicy: .returnPartiallyParsedIfPossible)
        return (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
    }
}
