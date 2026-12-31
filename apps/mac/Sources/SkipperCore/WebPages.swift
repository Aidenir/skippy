import Foundation
import SkipperProtocol

extension SavedServer {
    /// Where this Mac finds a page of the server. Nil when only the server's own computer can
    /// open it.
    public func url(of page: WebPage) -> URL? {
        if isLocal { return URL(string: "http://localhost:\(page.port)") }
        // An IPv6 address keeps its brackets.
        guard !page.onlyLocal, let port = address.lastIndex(of: ":") else { return nil }
        return URL(string: "http://\(address[..<port]):\(page.port)")
    }

    /// Such as `localhost:3000`.
    public func name(of page: WebPage) -> String {
        guard let url = url(of: page) else { return "localhost:\(page.port)" }
        return String(url.absoluteString.dropFirst("http://".count))
    }
}

extension Overview {
    /// The pages that were started in this chat, its task or a terminal beside it. The
    /// project's own chat has all of the project.
    public func webPages(beside chat: Chat) -> [WebPage] {
        let nearby = Set(terminals(beside: chat).map(\.id))
        return webPages.values.filter { page in
            if page.chatId == chat.id { return true }
            if let taskId = chat.taskId { return page.taskId == taskId }
            if let projectId = chat.projectId { return page.projectId == projectId }
            return page.terminalId.map(nearby.contains) ?? false
        }
        .sorted { ($0.port, $0.id) < ($1.port, $1.id) }
    }

    /// The terminal or the chat that a page was started in.
    public func origin(of page: WebPage) -> String? {
        if let terminal = page.terminalId.flatMap({ terminals[$0] }) {
            return "Terminal \(terminal.name)"
        }
        return page.chatId.flatMap { chats[$0] }.map { name(of: $0) }
    }
}

extension ServerSession {
    /// The pages that this Mac can open.
    var webPageEntries: [PaletteEntry] {
        overview.webPages.values.filter { server.url(of: $0) != nil }
            .sorted { ($0.port, $0.id) < ($1.port, $1.id) }
            .map { page in
                let origin = overview.origin(of: page)
                return PaletteEntry(
                    .webPage(page.id), title: server.name(of: page), detail: origin ?? "Web page",
                    keywords: ["Web Page", "Browser", "Site", "Preview", origin ?? ""])
            }
    }
}
