import Foundation
import SkipperProtocol

extension FakeServer {
    /// Looks only in messages, and for the whole text at once. The app finds titles by itself.
    func search(_ query: SearchQuery, in items: [Item]) -> QueryOutcome {
        let found = items.compactMap { item -> SearchResult? in
            let text: String
            switch item.content {
            case .userMessage(let message): text = message.text
            case .agentMessage(let message): text = message.text
            default: return nil
            }
            let line = text.replacing("\n", with: " ")
            guard !query.text.isEmpty,
                let range = line.range(
                    of: query.text, options: [.caseInsensitive, .diacriticInsensitive])
            else { return nil }
            let start = line.index(range.lowerBound, offsetBy: -40, limitedBy: line.startIndex)
            let end = line.index(range.upperBound, offsetBy: 80, limitedBy: line.endIndex)
            let before = line[(start ?? line.startIndex)..<range.lowerBound]
            let pieces = [
                SearchText(text: (start == nil ? "" : "…") + before, matches: false),
                SearchText(text: String(line[range]), matches: true),
                SearchText(
                    text: line[range.upperBound..<(end ?? line.endIndex)] + (end == nil ? "" : "…"),
                    matches: false),
            ]
            let target = MessageTarget(
                chatId: item.chatId, itemId: item.id, position: item.position)
            return SearchResult(
                target: .message(target),
                title: [SearchText(text: chats[item.chatId]?.title ?? "", matches: false)],
                excerpt: pieces.filter { !$0.text.isEmpty }, updatedAt: item.createdAt)
        }
        let newest = found.sorted { $0.updatedAt > $1.updatedAt }.prefix(Int(query.limit))
        return .searchResults(SearchResults(results: Array(newest)))
    }
}
