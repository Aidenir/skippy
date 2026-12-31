import SkipperCore
import SwiftUI

struct MarkdownView: View {
    let text: String
    @Environment(AppModel.self) private var model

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
            \.openURL,
            OpenURLAction { url in
                if isWebLink(url) { return .systemAction }
                switch url.scheme {
                case Self.fileScheme:
                    let parts = URLComponents(url: url, resolvingAgainstBaseURL: false)
                    model.openFile(named: parts?.queryItems?.first?.value ?? "")
                case nil: model.openFile(named: url.relativeString.removingPercentEncoding ?? "")
                case "file": model.openFile(named: url.absoluteString)
                default: return .discarded
                }
                return .handled
            })
    }

    /// For the names of files, which open in a panel.
    private static let fileScheme = "skipper-file"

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
        case .table(let header, let rows): table(header, rows)
        case .rule: Rectangle().fill(Theme.line).frame(height: 1)
        }
    }

    private func table(_ header: [String], _ rows: [[String]]) -> some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 18, verticalSpacing: 8) {
                GridRow { cells(header) }.fontWeight(.semibold)
                ForEach(rows.indices, id: \.self) { index in
                    Rectangle().fill(Theme.line).frame(height: 1)
                        .gridCellUnsizedAxes(.horizontal)
                    GridRow { cells(rows[index]) }
                }
            }
            .font(.system(size: 13))
            .padding(12)
        }
        .scrollIndicators(.automatic)
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.line))
    }

    private func cells(_ texts: [String]) -> some View {
        ForEach(texts.indices, id: \.self) { index in
            Text(inline(texts[index]))
                .frame(maxWidth: 320, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace,
            failurePolicy: .returnPartiallyParsedIfPossible)
        guard var result = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        let names = result.runs.filter {
            $0.inlinePresentationIntent?.contains(.code) == true && $0.link == nil
        }
        for range in names.map(\.range) {
            let name = String(result[range].characters)
            guard FileMention.looksLikeFile(name) else { continue }
            var link = URLComponents()
            link.scheme = Self.fileScheme
            link.host = "open"
            link.queryItems = [URLQueryItem(name: "name", value: name)]
            result[range].link = link.url
        }
        return result
    }
}
