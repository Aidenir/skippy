import SkipperProtocol
import SwiftUI

/// Everything the app can do from the keyboard.
///
/// Menus and shortcuts read this list, and so will the command palette.
enum AppAction: String, CaseIterable, Identifiable {
    case newChat, renameChat, pinChat, archiveChat, stopAgent
    case showNeedsYou, showAllChats, toggleSidebar, toggleChatSidebar
    case addServer, nextServer, openExample, removeServer
    case checkForUpdates

    enum Menu: String, CaseIterable, Identifiable {
        case chat = "Chat"
        case view = "View"
        case server = "Server"
        case app = "Skipper"

        var id: String { rawValue }
    }

    var id: String { rawValue }

    var menu: Menu {
        switch self {
        case .newChat, .renameChat, .pinChat, .archiveChat, .stopAgent: .chat
        case .showNeedsYou, .showAllChats, .toggleSidebar, .toggleChatSidebar: .view
        case .addServer, .nextServer, .openExample, .removeServer: .server
        case .checkForUpdates: .app
        }
    }

    var shortcut: KeyboardShortcut? {
        switch self {
        case .newChat: KeyboardShortcut("n")
        case .stopAgent: KeyboardShortcut(".")
        case .showNeedsYou: KeyboardShortcut("0")
        case .showAllChats: KeyboardShortcut("o", modifiers: [.command, .shift])
        case .toggleSidebar: KeyboardShortcut("s", modifiers: [.command, .control])
        case .toggleChatSidebar: KeyboardShortcut("t", modifiers: [.command, .control])
        case .nextServer: KeyboardShortcut("`", modifiers: [.command, .control])
        case .renameChat, .pinChat, .archiveChat, .addServer, .openExample, .removeServer,
            .checkForUpdates:
            nil
        }
    }

    @MainActor func title(in model: AppModel) -> String {
        switch self {
        case .newChat: "New Chat…"
        case .renameChat: "Rename Chat…"
        case .pinChat: isPinned(in: model) ? "Unpin Chat" : "Pin Chat"
        case .archiveChat: "Archive Chat…"
        case .stopAgent: "Stop Agent…"
        case .showNeedsYou: "Show Needs You"
        case .showAllChats: "Show All Chats"
        case .toggleSidebar: model.showsSidebar ? "Hide Sidebar" : "Show Sidebar"
        case .toggleChatSidebar: model.showsChatSidebar ? "Hide Tasks" : "Show Tasks"
        case .addServer: "Add Server…"
        case .nextServer: "Next Server"
        case .openExample: "Open Example Server"
        case .removeServer: "Remove Server…"
        case .checkForUpdates: "Check for Updates…"
        }
    }

    @MainActor private func isPinned(in model: AppModel) -> Bool {
        model.chat.map { model.preferences.pinned.contains($0.id) } ?? false
    }

    @MainActor func isEnabled(in model: AppModel) -> Bool {
        if self == .checkForUpdates { return Updates.shared.isAvailable }
        if model.pairing != nil { return self == .openExample }
        let isOnline = model.session?.status == .online
        return switch self {
        case .newChat: isOnline
        case .renameChat, .archiveChat: isOnline && model.chat != nil
        case .pinChat: model.chat != nil
        case .stopAgent: isOnline && model.canStop
        case .nextServer: model.sessions.count > 1
        case .showNeedsYou, .showAllChats, .removeServer: model.session != nil
        case .toggleSidebar, .toggleChatSidebar, .addServer, .openExample, .checkForUpdates: true
        }
    }

    @MainActor func run(in model: AppModel) {
        guard isEnabled(in: model) else { return }
        switch self {
        case .newChat: model.sheet = .newChat
        case .renameChat: model.sheet = model.chat.map { .rename($0) }
        case .pinChat: if let chat = model.chat { model.preferences.togglePin(chat.id) }
        case .archiveChat: if let chat = model.chat { model.confirmArchive(chat) }
        case .stopAgent: if let chat = model.chat { model.confirmStop(chat) }
        case .showNeedsYou: model.destination = .needsYou
        case .showAllChats: model.destination = .allChats
        case .toggleSidebar: model.showsSidebar.toggle()
        case .toggleChatSidebar: model.showsChatSidebar.toggle()
        case .addServer: model.pairing = PairingDraft()
        case .nextServer: model.selectNextServer()
        case .openExample: Task { await model.openExample() }
        case .removeServer: model.confirmRemoveServer()
        case .checkForUpdates: Updates.shared.check()
        }
    }
}

extension AppModel {
    /// A turn is running, by an agent that can be stopped.
    var canStop: Bool {
        guard let session, let chat, let turn = session.overview.runningTurn(in: chat.id)
        else { return false }
        return session.agents.first { $0.id == turn.agentId }?.abilities.interrupt ?? false
    }

    fileprivate func confirmStop(_ chat: Chat) {
        confirmation = Confirmation(
            title: "Stop the agent?",
            message: "What it has done so far stays. It goes on when you send a message.",
            button: "Stop"
        ) { [weak self] in self?.perform(.interrupt(Interrupt(chatId: chat.id))) }
    }

    fileprivate func confirmArchive(_ chat: Chat) {
        confirmation = Confirmation(
            title: "Archive “\(chat.title)”?",
            message: "It leaves the sidebar. You find it again under All chats.",
            button: "Archive"
        ) { [weak self] in
            guard let self else { return }
            perform(.archiveChat(ArchiveChat(chatId: chat.id, archived: true)))
            let next = session?.overview.chatsByActivity.first { $0.id != chat.id }
            destination = next.map { .chat($0.id) } ?? .allChats
        }
    }

    fileprivate func confirmRemoveServer() {
        guard let session else { return }
        confirmation = Confirmation(
            title: "Remove “\(session.server.name)” from this Mac?",
            message: "Its projects and chats stay on the server. To get back in, pair it again.",
            button: "Remove"
        ) { [weak self] in self?.remove(session) }
    }
}

struct ActionMenus: Commands {
    let model: AppModel

    var body: some Commands {
        CommandGroup(after: .appInfo) { buttons(for: .app) }
        CommandGroup(replacing: .newItem) { buttons(for: .chat) }
        CommandGroup(replacing: .sidebar) { buttons(for: .view) }
        CommandMenu(AppAction.Menu.server.rawValue) { buttons(for: .server) }
    }

    private func buttons(for menu: AppAction.Menu) -> some View {
        ForEach(AppAction.allCases.filter { $0.menu == menu }) { action in
            Button(action.title(in: model)) { action.run(in: model) }
                .keyboardShortcut(action.shortcut)
                .disabled(!action.isEnabled(in: model))
        }
    }
}
