import AppKit
import SkipperCore
import SkipperProtocol

extension AppAction {
    /// Other words that people use for it.
    var searchWords: [String] {
        switch self {
        case .newProject: ["Create", "Add", "Ticket", "Linear"]
        case .newChat: ["Create", "Add", "Conversation", "Quick Chat"]
        case .newTask: ["Create", "Add", "Todo"]
        case .rename: ["Title", "Name", "Edit"]
        case .pin: ["Favorite", "Star", "Keep"]
        case .archive: ["Delete", "Remove", "Hide"]
        case .stopAgent: ["Interrupt", "Cancel", "Pause", "Kill"]
        case .newTerminal: ["Shell", "Console", "Command Line", "Open"]
        case .toggleTerminals: ["Shell", "Console", "Command Line", "Toggle"]
        case .toggleFiles: ["Toggle", "Folder", "Editor", "Code", "Open"]
        case .showChanges: ["Diff", "Review", "Comment", "Git"]
        case .saveFile: ["Write"]
        case .movePanelLeft, .movePanelRight, .movePanelUp, .movePanelDown: ["Split", "Panel"]
        case .widenPanel, .narrowPanel, .raisePanel, .lowerPanel: ["Resize", "Size"]
        case .closePanel: ["Panel"]
        case .reopenPanel: ["Panel", "Undo", "Restore"]
        case .resetPanels: ["Layout", "Reset", "Standard"]
        case .nextTab, .nextPanel: ["Switch", "Focus"]
        case .showNeedsYou: ["Inbox", "Questions", "Waiting", "Notifications"]
        case .toggleTasks: ["Overview", "List"]
        case .showAllProjects, .showAllChats: ["Archived", "History", "List"]
        case .toggleSidebar, .toggleChatSidebar: ["Show", "Hide", "Toggle"]
        case .connections: ["Settings", "API Key", "Sign In", "Connect", "Tickets"]
        case .addServer: ["Pair", "Connect"]
        case .nextServer: ["Switch"]
        case .openExample: ["Demo", "Try"]
        case .removeServer: ["Delete", "Disconnect", "Forget"]
        case .checkForUpdates: ["Upgrade", "Version", "Install"]
        case .openPalette: []
        }
    }

    @MainActor func entry(in model: AppModel) -> PaletteEntry {
        let title = title(in: model)
        let isAboutProjects =
            title.contains(ProjectWord.capitalOne) || title.contains(ProjectWord.capitalMany)
        return PaletteEntry(
            .action(rawValue), title: title, detail: menu.rawValue,
            keywords: searchWords + (isAboutProjects ? ProjectWord.alsoCalled : []))
    }
}

extension SettingsPage {
    /// What is on the page.
    var searchWords: [String] {
        switch self {
        case .general:
            ["Preferences", "Notifications", "Sound", "Appearance", "Light", "Dark", "Theme", "Return"]
        case .agents:
            ["Preferences", "Start Folder", "Default Agent", "Model", "Version", "Allowed"]
        case .shortcuts: ["Preferences", "Keyboard", "Keys", "Hotkeys"]
        case .connections: ["Preferences", "API Key", "Account", "Tickets", "Pull Requests"]
        case .server: ["Preferences", "Paired Devices", "Address", "Version", "Update"]
        }
    }

    var entry: PaletteEntry {
        PaletteEntry(
            .setting(rawValue), title: "\(title) Settings", detail: "Settings",
            keywords: searchWords)
    }
}

extension AppModel {
    func togglePalette() {
        if palette != nil { return closePalette() }
        guard pairing == nil, sheet == nil, confirmation == nil else { return }
        let actions = AppAction.allCases.filter { $0 != .openPalette && $0.isEnabled(in: self) }
        let others = sessions.filter { $0 !== session }.map(\.server).map {
            PaletteEntry(
                .server($0.id), title: $0.name, detail: "Go to this server",
                keywords: ["Server", "Switch"])
        }
        let commands =
            actions.map { $0.entry(in: self) }
            + (session == nil ? [] : SettingsPage.allCases.map(\.entry)) + others
        palette = Palette(commands: commands, session: session, project: currentProject)
    }

    func closePalette() {
        palette?.close()
        palette = nil
    }

    /// Also the project of a task's chat.
    var currentProject: Project? {
        project ?? chat.flatMap { session?.overview.project(of: $0) }
    }

    /// Also when a terminal or a file is in front of them.
    private func openMessages(of chatId: ChatId) {
        destination = .chat(chatId)
        if let chat = session?.overview.chats[chatId] { show(.chat, in: chat) }
    }

    /// What needs a second yes ends up in `confirmation`.
    func run(_ target: PaletteEntry.Target) {
        guard let overview = session?.overview else {
            if case .action(let name) = target { AppAction(rawValue: name)?.run(in: self) }
            return
        }
        switch target {
        case .action(let name): AppAction(rawValue: name)?.run(in: self)
        case .setting(let name): SettingsPage(rawValue: name).map(openSettings)
        case .server(let id):
            if let other = sessions.first(where: { $0.server.id == id }) { select(other.server) }
        case .project(let id):
            if let project = overview.projects[id] { destination = .chat(project.chatId) }
        case .task(let id): if let task = overview.tasks[id] { open(task) }
        case .chat(let id): destination = .chat(id)
        case .pullRequest(let id):
            if let url = overview.pullRequests[id].flatMap({ URL(string: $0.url) }),
                url.scheme == "https"
            {
                NSWorkspace.shared.open(url)
            }
        case .webPage(let id):
            if let session, let page = overview.webPages[id] { open(page, on: session) }
        case .merge(let id):
            if let pullRequest = overview.pullRequests[id], pullRequest.isReady,
                let details = pullRequest.details,
                let method = details.defaultMergeMethod ?? details.mergeMethods.first
            {
                confirmMerge(pullRequest, with: method)
            }
        case .message(let chatId, let itemId, let position):
            openMessages(of: chatId)
            revealed = RevealedMessage(chatId: chatId, itemId: itemId, position: position)
        case .send(let text, let chatId):
            openMessages(of: chatId)
            session?.sendMessage(text, to: chatId)
        case .newTask(let title, let projectId):
            destination = .tasks(projectId)
            let create = CreateTask(
                projectId: projectId, parentId: nil, title: title, description: "", ticketId: nil)
            Task {
                if let failure = await createTask(create, startsNow: false) { alert = failure }
            }
        }
    }
}

/// A message to scroll to.
struct RevealedMessage: Equatable {
    let chatId: ChatId
    let itemId: ItemId
    let position: UInt64
}
