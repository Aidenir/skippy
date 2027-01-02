import SkipperCore
import SkipperProtocol
import SwiftUI

/// Everything the app can do from the keyboard.
///
/// Menus, shortcuts and the command palette read this list.
enum AppAction: String, CaseIterable, Identifiable {
    case newProject, newChat, newTask, rename, pin, archive, stopAgent
    case newTerminal, toggleTerminals, toggleFiles, showChanges, saveFile
    case nextTab, nextPanel, movePanelLeft, movePanelRight, movePanelUp, movePanelDown
    case widenPanel, narrowPanel, raisePanel, lowerPanel, closePanel, reopenPanel, resetPanels
    case openPalette, showNeedsYou, toggleTasks, showAllProjects, showAllChats
    case toggleSidebar, toggleChatSidebar
    case connections, addServer, nextServer, openExample, removeServer
    case checkForUpdates

    enum Menu: String, CaseIterable, Identifiable {
        case work = "Work"
        case view = "View"
        case panel = "Panel"
        case server = "Server"
        case app = "Skipper"

        var id: String { rawValue }
    }

    var id: String { rawValue }

    var menu: Menu {
        switch self {
        case .newProject, .newChat, .newTask, .rename, .pin, .archive, .stopAgent, .saveFile:
            .work
        case .newTerminal, .toggleTerminals, .toggleFiles, .showChanges, .nextTab, .nextPanel,
            .movePanelLeft, .movePanelRight, .movePanelUp, .movePanelDown, .widenPanel, .narrowPanel, .raisePanel, .lowerPanel,
            .closePanel, .reopenPanel, .resetPanels:
            .panel
        case .openPalette, .showNeedsYou, .toggleTasks, .showAllProjects, .showAllChats,
            .toggleSidebar, .toggleChatSidebar:
            .view
        case .connections, .addServer, .nextServer, .openExample, .removeServer: .server
        case .checkForUpdates: .app
        }
    }

    var shortcut: KeyboardShortcut? {
        switch self {
        case .newProject: KeyboardShortcut("n")
        case .newChat: KeyboardShortcut("n", modifiers: [.command, .shift])
        case .newTask: KeyboardShortcut("n", modifiers: [.command, .option])
        case .stopAgent: KeyboardShortcut(".")
        case .newTerminal: KeyboardShortcut("`", modifiers: .control)
        case .toggleTerminals: KeyboardShortcut("j")
        case .nextTab: KeyboardShortcut(.tab, modifiers: .control)
        case .nextPanel: KeyboardShortcut("]", modifiers: [.command, .option])
        case .movePanelLeft: KeyboardShortcut(.leftArrow, modifiers: [.command, .option, .control])
        case .movePanelRight: KeyboardShortcut(.rightArrow, modifiers: [.command, .option, .control])
        case .movePanelUp: KeyboardShortcut(.upArrow, modifiers: [.command, .option, .control])
        case .movePanelDown: KeyboardShortcut(.downArrow, modifiers: [.command, .option, .control])
        case .widenPanel: KeyboardShortcut("=", modifiers: [.command, .control])
        case .narrowPanel: KeyboardShortcut("-", modifiers: [.command, .control])
        case .raisePanel: KeyboardShortcut("=", modifiers: [.command, .option, .control])
        case .lowerPanel: KeyboardShortcut("-", modifiers: [.command, .option, .control])
        case .closePanel: KeyboardShortcut("w", modifiers: [.command, .shift])
        case .reopenPanel: KeyboardShortcut("r", modifiers: [.command, .shift])
        case .toggleFiles: KeyboardShortcut("e", modifiers: [.command, .shift])
        case .showChanges: KeyboardShortcut("g", modifiers: [.command, .shift])
        case .saveFile: KeyboardShortcut("s")
        case .openPalette: KeyboardShortcut("k")
        case .showNeedsYou: KeyboardShortcut("0")
        case .toggleTasks: KeyboardShortcut("t", modifiers: [.command, .shift])
        case .showAllProjects: KeyboardShortcut("p", modifiers: [.command, .shift])
        case .showAllChats: KeyboardShortcut("o", modifiers: [.command, .shift])
        case .toggleSidebar: KeyboardShortcut("s", modifiers: [.command, .control])
        case .toggleChatSidebar: KeyboardShortcut("t", modifiers: [.command, .control])
        case .nextServer: KeyboardShortcut("`", modifiers: [.command, .control])
        case .resetPanels, .rename, .pin, .archive, .connections, .addServer, .openExample, .removeServer,
            .checkForUpdates:
            nil
        }
    }

    @MainActor func title(in model: AppModel) -> String {
        switch self {
        case .newProject: "New \(ProjectWord.capitalOne)"
        case .newChat: "New Chat"
        case .newTask: "New Task…"
        case .rename: "Rename \(kind(in: model))…"
        case .pin: "\(isPinned(in: model) ? "Unpin" : "Pin") \(kind(in: model))"
        case .archive: "Archive \(kind(in: model))…"
        case .stopAgent: "Stop Agent…"
        case .newTerminal: "New Terminal"
        case .toggleTerminals: model.showsTerminals ? "Hide Terminals" : "Show Terminals"
        case .nextTab: "Next Tab"
        case .nextPanel: "Next Panel"
        case .movePanelLeft: "Move Tab Left"
        case .movePanelRight: "Move Tab Right"
        case .movePanelUp: "Move Tab Up"
        case .movePanelDown: "Move Tab Down"
        case .widenPanel: "Make Panel Wider"
        case .narrowPanel: "Make Panel Narrower"
        case .raisePanel: "Make Panel Taller"
        case .lowerPanel: "Make Panel Shorter"
        case .closePanel: "Close Tab"
        case .reopenPanel: "Reopen Closed Tab"
        case .resetPanels: "Put Panels Back in Order"
        case .toggleFiles: model.showsFiles ? "Hide Files" : "Show Files"
        case .showChanges: "Show Code Changes"
        case .saveFile: "Save File"
        case .openPalette: "Search and Commands…"
        case .showNeedsYou: "Show Needs You"
        case .toggleTasks: model.showsTasks ? "Hide All Tasks" : "Show All Tasks"
        case .showAllProjects: "Show All \(ProjectWord.capitalMany)"
        case .showAllChats: "Show All Quick Chats"
        case .toggleSidebar: model.showsSidebar ? "Hide Sidebar" : "Show Sidebar"
        case .toggleChatSidebar:
            model.showsDetails ? "Hide Chat Details" : "Show Chat Details"
        case .connections: "Linear and GitHub…"
        case .addServer: "Add Server…"
        case .nextServer: "Next Server"
        case .openExample: "Open Example Server"
        case .removeServer: "Remove Server…"
        case .checkForUpdates: "Check for Updates…"
        }
    }

    @MainActor private func isPinned(in model: AppModel) -> Bool {
        if let project = model.project { return project.pinned }
        return model.chat.map { model.preferences.pinned.contains($0.id) } ?? false
    }

    /// A project's own chat and task list stand for the whole project.
    @MainActor private func kind(in model: AppModel) -> String {
        model.project == nil ? "Chat" : ProjectWord.capitalOne
    }

    @MainActor func isEnabled(in model: AppModel) -> Bool {
        if self == .checkForUpdates { return Updates.shared.isAvailable }
        if model.pairing != nil { return self == .openExample }
        let isOnline = model.session?.status == .online
        return switch self {
        case .newProject, .newChat: isOnline
        case .newTask: isOnline && model.project != nil
        case .rename, .archive: isOnline && (model.project != nil || model.chat != nil)
        case .pin: model.project.map { _ in isOnline } ?? (model.chat?.projectId == nil && model.chat != nil)
        case .toggleTasks: model.currentProject != nil
        case .stopAgent: isOnline && model.canStop
        case .newTerminal: isOnline && model.workChat != nil
        case .toggleTerminals: model.showsTerminals || isOnline && model.workChat != nil
        case .nextTab, .nextPanel, .movePanelLeft, .movePanelRight, .movePanelUp, .movePanelDown,
            .widenPanel, .narrowPanel, .raisePanel, .lowerPanel, .closePanel, .reopenPanel,
            .resetPanels:
            model.canArrange(self)
        case .toggleFiles, .toggleChatSidebar: model.workChat != nil
        case .showChanges: !model.changesOnScreen.isEmpty
        case .saveFile: isOnline && model.frontDocument?.isEdited == true
        case .openPalette: model.sheet == nil && model.confirmation == nil
        case .nextServer: model.sessions.count > 1
        case .showNeedsYou, .showAllProjects, .showAllChats, .connections, .removeServer:
            model.session != nil
        case .toggleSidebar, .addServer, .openExample, .checkForUpdates: true
        }
    }

    @MainActor func run(in model: AppModel) {
        guard isEnabled(in: model) else { return }
        switch self {
        case .newProject: model.openNewWork(.project)
        case .newChat: model.openNewWork(.chat)
        case .newTask: model.sheet = model.project.map { .newTask($0) }
        case .rename:
            model.sheet = model.project.map { .renameProject($0) } ?? model.chat.map { .rename($0) }
        case .pin:
            if let project = model.project {
                model.togglePin(project)
            } else if let chat = model.chat {
                model.preferences.togglePin(chat.id)
            }
        case .archive:
            if let project = model.project {
                model.confirmArchive(project)
            } else if let chat = model.chat {
                model.confirmArchive(chat)
            }
        case .stopAgent: if let chat = model.chat { model.confirmStop(chat) }
        case .newTerminal: if let chat = model.goToWorkChat() { model.openTerminal(beside: chat) }
        case .toggleTerminals: model.toggleTerminals()
        case .nextTab, .nextPanel, .movePanelLeft, .movePanelRight, .movePanelUp, .movePanelDown,
            .widenPanel, .narrowPanel, .raisePanel, .lowerPanel, .closePanel, .reopenPanel,
            .resetPanels:
            model.arrange(self)
        case .toggleFiles: model.toggleFiles()
        case .showChanges:
            if let source = model.changesOnScreen.first { model.showChanges(source, of: nil) }
        case .saveFile: if let document = model.frontDocument { model.saveFile(document) }
        case .openPalette: model.togglePalette()
        case .showNeedsYou: model.destination = .needsYou
        case .toggleTasks: model.toggleTasks()
        case .showAllProjects: model.destination = .allProjects
        case .showAllChats: model.destination = .allChats
        case .connections: model.openSettings(.connections)
        case .toggleSidebar: model.showsSidebar.toggle()
        case .toggleChatSidebar: model.toggleDetails()
        case .addServer: model.pairing = PairingDraft()
        case .nextServer: model.selectNextServer()
        case .openExample: Task { await model.openExample() }
        case .removeServer: model.confirmRemoveServer()
        case .checkForUpdates: Updates.shared.check()
        }
    }
}

extension AppModel {
    /// What the chat on screen has changed.
    var changesOnScreen: [ChangesSource] {
        chat.flatMap { session?.overview.changes(for: $0) } ?? []
    }

    func togglePin(_ project: Project) {
        perform(
            .editProject(
                EditProject(
                    projectId: project.id, title: nil, agentId: nil, pinned: !project.pinned,
                    archived: nil, automaticFixes: nil)))
    }

    func setArchived(_ project: Project, _ archived: Bool) {
        perform(
            .editProject(
                EditProject(
                    projectId: project.id, title: nil, agentId: nil, pinned: nil,
                    archived: archived, automaticFixes: nil)))
    }

    func confirmArchive(_ project: Project) {
        confirmation = Confirmation(
            title: "Archive “\(project.name)”?",
            message: "It leaves the sidebar with all its chats. You find it again under All \(ProjectWord.many).",
            button: "Archive"
        ) { [weak self] in
            guard let self else { return }
            if self.project?.id == project.id { destination = .allProjects }
            setArchived(project, true)
        }
    }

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
            title: "Archive “\(chat.name)”?",
            message: chat.projectId == nil
                ? "It leaves the sidebar. You find it again under All chats."
                : "It leaves the sidebar. You find it again through its task.",
            button: "Archive"
        ) { [weak self] in
            guard let self else { return }
            perform(.archiveChat(ArchiveChat(chatId: chat.id, archived: true)))
            let next = session?.overview.chatsByActivity.first { $0.id != chat.id }
            destination = next.map { .chat($0.id) } ?? .allChats
        }
    }

    fileprivate func confirmRemoveServer() {
        if let session { confirmation = removal(of: session) }
    }

    func removal(of session: ServerSession) -> Confirmation {
        Confirmation(
            title: "Remove “\(session.server.name)” from this Mac?",
            message: "Its \(ProjectWord.many) and chats stay on the server. To get back in, pair it again.",
            button: "Remove"
        ) { [weak self] in self?.remove(session) }
    }
}

struct ActionMenus: Commands {
    let model: AppModel

    var body: some Commands {
        CommandGroup(after: .appInfo) { buttons(for: .app) }
        CommandGroup(replacing: .newItem) { buttons(for: .work) }
        CommandGroup(replacing: .sidebar) { buttons(for: .view) }
        CommandMenu(AppAction.Menu.panel.rawValue) { buttons(for: .panel) }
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
