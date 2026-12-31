import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// A web page that runs on the server, in the sidebar of a chat.
struct WebPageRow: View {
    let page: WebPage
    let chat: Chat
    let session: ServerSession
    @Environment(AppModel.self) private var model

    private var canOpen: Bool { session.server.url(of: page) != nil }

    var body: some View {
        if canOpen {
            Button { model.open(page, on: session) } label: {
                row.frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .help("Open in your browser")
        } else {
            row
        }
    }

    private var row: some View {
        SideRow(title: session.server.name(of: page), isMuted: !canOpen) {
            Image(systemName: "globe").foregroundStyle(Theme.muted)
        } detail: {
            if let note {
                Text(note).font(.system(size: 12)).foregroundStyle(Theme.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var note: String? {
        if !canOpen { return "Only opens on \(session.server.name) itself" }
        return page.chatId == chat.id ? nil : session.overview.origin(of: page)
    }
}

/// The same pages in one line, for when the sidebar is hidden.
struct WebPageLine: View {
    let pages: [WebPage]
    let session: ServerSession
    @Environment(AppModel.self) private var model

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 14) {
                ForEach(pages, id: \.id) { page in
                    let label = Label(session.server.name(of: page), systemImage: "globe")
                    if session.server.url(of: page) != nil {
                        Button { model.open(page, on: session) } label: { label }
                            .buttonStyle(.plain)
                            .help("Open in your browser")
                    } else {
                        label.foregroundStyle(Theme.muted)
                            .help("Only opens on \(session.server.name) itself")
                    }
                }
            }
            .font(.system(size: 12))
            .padding(.vertical, 8)
        }
        .scrollIndicators(.never)
        .fixedSize(horizontal: false, vertical: true)
    }
}

extension AppModel {
    /// Opens in the user's own browser, where they are signed in.
    func open(_ page: WebPage, on session: ServerSession) {
        if let url = session.server.url(of: page) { NSWorkspace.shared.open(url) }
    }
}
