import SkipperCore
import SkipperProtocol

/// The four buttons at the top right. Each one shows its view, and hides it when it is there.
extension AppModel {
    /// The chat that files, terminals and details belong to. Beside the task list, that is the
    /// chat the user came from.
    var workChat: Chat? {
        guard case .tasks = destination, let project, let overview = session?.overview
        else { return chat }
        let last = chatBeforeTasks.flatMap { overview.chats[$0] }
        if let last, overview.project(of: last)?.id == project.id { return last }
        return overview.chats[project.chatId]
    }

    /// Leaves the task list, because the other views are beside a chat.
    func goToWorkChat() -> Chat? {
        let workChat = workChat
        if chat == nil, let workChat { destination = .chat(workChat.id) }
        return workChat
    }

    private var front: [PanelContent] { chat.map { layout(of: $0).front } ?? [] }

    var showsTasks: Bool {
        if case .tasks = destination { true } else { false }
    }
    var showsFiles: Bool { front.contains(.files) }
    var showsTerminals: Bool { front.contains(where: \.isTerminal) }
    var showsDetails: Bool {
        guard let chat else { return false }
        return detailsOnScreen == chat.id && front.contains(.chat)
    }

    func toggleTasks() {
        if showsTasks {
            _ = goToWorkChat()
        } else if let project = currentProject {
            destination = .tasks(project.id)
        }
    }

    func toggleFiles() {
        let isOpen = showsFiles
        guard let chat = goToWorkChat() else { return }
        if isOpen {
            layoutsBeforeHiding[chat.id, default: [:]][.toggleFiles] = layout(of: chat)
            close(.files, in: chat)
        } else {
            putBack(.toggleFiles, in: chat) { $0 == .files }
            show(.files, in: chat)
        }
    }

    /// Only when nothing else in the layout has changed since.
    private func putBack(
        _ action: AppAction, in chat: Chat, _ isHidden: (PanelContent) -> Bool
    ) {
        guard let before = layoutsBeforeHiding[chat.id]?.removeValue(forKey: action),
            before.keeping({ !isHidden($0) }) == layout(of: chat)
        else { return }
        preferences.setLayout(before, for: chat.id)
    }

    /// Hiding leaves what runs in the terminals alone. The next click brings them back. Only a
    /// chat without any gets a new one, and a second click while it opens does not add another.
    func toggleTerminals() {
        let isOpen = showsTerminals
        guard let chat = goToWorkChat() else { return }
        let layout = layout(of: chat)
        if isOpen {
            layoutsBeforeHiding[chat.id, default: [:]][.toggleTerminals] = layout
            preferences.setLayout(layout.keeping { !$0.isTerminal }, for: chat.id)
        } else if let behind = layout.contents.last(where: \.isTerminal) {
            show(behind, in: chat)
        } else {
            let hidden = hiddenTerminals(of: chat)
            if hidden.isEmpty {
                if !openingTerminals.contains(chat.id) { openTerminal(beside: chat) }
                return
            }
            putBack(.toggleTerminals, in: chat, \.isTerminal)
            // Adds those that were not there before, and keeps the tabs that were in front.
            let known = self.layout(of: chat).contents
            for terminal in hidden where !known.contains(.terminal(terminal.id)) {
                show(.terminal(terminal.id), in: chat)
            }
            newTerminal = self.layout(of: chat).frontTerminal
        }
    }

    func toggleDetails() {
        let isOpen = showsDetails
        guard let chat = goToWorkChat() else { return }
        if isOpen {
            allowsDetails = false
            openedDetails = []
        } else {
            allowsDetails = true
            openedDetails.insert(chat.id)
            // The chat can be behind another tab.
            show(.chat, in: chat)
        }
    }
}
