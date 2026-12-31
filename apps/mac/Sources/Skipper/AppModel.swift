import AppKit
import SkipperCore
import SkipperFake
import SkipperProtocol
import SwiftUI

/// What the main part of the window shows.
enum Destination: Hashable {
    case chat(ChatId)
    /// Every task of a project.
    case tasks(ProjectId)
    case needsYou
    case allProjects
    case allChats
}

enum Sheet: Identifiable, Equatable {
    case newProject
    case newChat
    case rename(Chat)
    case renameProject(Project)
    case newTask(Project)
    case editTask(ProjectTask)
    case editMessage(Item, UserMessage)
    case renameServer(SavedServer)

    var id: String {
        switch self {
        case .newProject: "newProject"
        case .newChat: "newChat"
        case .rename(let chat): chat.id
        case .renameProject(let project): project.id
        case .newTask(let project): "newTask-\(project.id)"
        case .editTask(let task): task.id
        case .editMessage(let item, _): item.id
        case .renameServer(let server): server.id.uuidString
        }
    }
}

/// Something that only happens after a second yes.
struct Confirmation {
    let title: String
    let message: String
    let button: String
    /// Something is lost or stopped.
    var isDestructive = true
    let run: @MainActor () -> Void
}

@MainActor @Observable
final class AppModel {
    private(set) var sessions: [ServerSession] = []
    private(set) var selectedServerId: UUID? {
        // What was asked or filled in for the other server must not end up on this one.
        didSet {
            guard selectedServerId != oldValue else { return }
            confirmation = nil
            sheet = nil
        }
    }
    private var destinations: [UUID: Destination] = [:]

    /// The pairing screen covers the window while this is set.
    var pairing: PairingDraft?
    var sheet: Sheet?
    var confirmation: Confirmation?
    /// The command palette is open while this is set.
    var palette: Palette?
    var revealed: RevealedMessage?
    /// Something went wrong that belongs to no other place.
    var alert: String?
    var settingsPage = SettingsPage.general
    /// Set for a moment when something other than a view wants the settings window.
    var wantsSettings = false
    var showsSidebar = true
    /// Whether the details may show beside a chat. They do when they have something to say.
    var allowsDetails = true
    /// The chats where the user asked for the details, which then also show with nothing in them.
    var openedDetails: Set<ChatId> = []
    /// The last chat that drew its details, told by its view.
    var detailsOnScreen: ChatId?
    /// Where the user came from when the task list opened.
    var chatBeforeTasks: ChatId? { selectedServerId.flatMap { chatsBeforeTasks[$0] } }
    @ObservationIgnored private var chatsBeforeTasks: [UUID: ChatId] = [:]
    /// The layouts that files and terminals were hidden from, to put them back in their places.
    @ObservationIgnored var layoutsBeforeHiding: [ChatId: [AppAction: PanelNode]] = [:]
    var drafts: [ChatId: Draft] = [:]
    /// Takes the keyboard as soon as it is on screen.
    var newTerminal: TerminalId?
    /// Kept while the app runs, so that nothing is lost when another chat is on screen.
    @ObservationIgnored var files: [ChatId: ChatFiles] = [:]
    /// Also kept, because of the comments that are not sent yet.
    @ObservationIgnored var changes: [ChatId: [ChangesSource: CodeChanges]] = [:]
    /// The panel in each chat that the keyboard works in, named by its front tab.
    var focusedPanels: [ChatId: PanelContent] = [:]
    /// What was closed, with the layout it was in. The last one comes back first.
    @ObservationIgnored var closedPanels: [ChatId: [ClosedPanel]] = [:]
    let preferences = Preferences()

    @ObservationIgnored let notifications = Notifications()
    @ObservationIgnored private let file = ServerFile.standard
    @ObservationIgnored private var started = false
    @ObservationIgnored private var exampleId: UUID?
    @ObservationIgnored private var exampleServer: FakeServer?

    var session: ServerSession? {
        sessions.first { $0.server.id == selectedServerId }
    }

    var destination: Destination? {
        get { selectedServerId.flatMap { destinations[$0] } ?? firstChat }
        set {
            guard let selectedServerId else { return }
            if case .tasks = newValue, !showsTasks {
                chatsBeforeTasks[selectedServerId] = chat?.id
            }
            destinations[selectedServerId] = newValue
        }
    }

    private var firstChat: Destination? {
        session?.overview.chatsByActivity.first.map { .chat($0.id) }
    }

    /// Stays with the chat on screen, also when another one becomes the most recent.
    func keepDestination() {
        guard let selectedServerId, destinations[selectedServerId] == nil else { return }
        destinations[selectedServerId] = firstChat
    }

    /// The chat on screen.
    var chat: Chat? {
        guard case .chat(let id) = destination else { return nil }
        return session?.overview.chats[id]
    }

    /// The project whose chat or tasks are on screen. A task's chat does not count.
    var project: Project? {
        guard let overview = session?.overview else { return nil }
        switch destination {
        case .tasks(let id): return overview.projects[id]
        case .chat(let id):
            return overview.chats[id].flatMap(overview.project(of:)).flatMap {
                $0.chatId == id ? $0 : nil
            }
        default: return nil
        }
    }

    // MARK: Servers

    func start(arguments: [String]) async {
        guard !started else { return }
        started = true
        reconnectOnWake()
        notifications.start(in: self)
        if arguments.contains("--example") {
            await openExample()
            if arguments.contains("--light") { Look.light.apply() }
            if arguments.contains("--pairing") { pairing = PairingDraft() }
            await runActions(in: arguments)
            return
        }
        do {
            for server in try file.load() { add(server, connect: Self.connect) }
        } catch {
            alert = "The list of servers could not be read. \(error.localizedDescription)"
        }
        // Opening a pairing link can also be what started the app.
        if sessions.isEmpty, pairing == nil { pairing = PairingDraft() }
    }

    /// Runs the actions named in `--run=name`, for taking pictures, and writes a message for
    /// `--draft=text`. The name is not a word of its own, because macOS would take that for a
    /// file to open, and show no window.
    private func runActions(in arguments: [String]) async {
        for _ in 0..<50 where session?.status != .online {
            try? await Task.sleep(for: .milliseconds(100))
        }
        for argument in arguments where argument.hasPrefix("--chat=") {
            let title = String(argument.dropFirst("--chat=".count))
            if let chat = session?.overview.chats.values.first(where: { $0.title == title }) {
                destination = .chat(chat.id)
            }
        }
        // Buttons that hide something need it on screen first.
        try? await Task.sleep(for: .milliseconds(1500))
        for argument in arguments {
            if argument.hasPrefix("--draft="), let chat {
                var file = DraftAttachment(
                    name: "Card design.pdf", mimeType: "application/pdf", data: Data())
                file.state = .ready
                drafts[chat.id] = Draft()
                drafts[chat.id]?.text = String(argument.dropFirst("--draft=".count))
                drafts[chat.id]?.attachments = [file]
            }
            guard argument.hasPrefix("--run=") else { continue }
            let name = String(argument.dropFirst("--run=".count))
            AppAction(rawValue: name)?.run(in: self)
            try? await Task.sleep(for: .milliseconds(300))
            print("DIAG \(name) shows=\(showsDetails) allows=\(allowsDetails) opened=\(openedDetails.count) at=\(Date.now.timeIntervalSince1970)")
            fflush(stdout)
            if let page = SettingsPage(rawValue: name) { openSettings(page) }
        }
        for argument in arguments where argument.hasPrefix("--type=") {
            palette?.text = String(argument.dropFirst("--type=".count))
        }
        for argument in arguments where argument.hasPrefix("--file=") {
            openFile(named: String(argument.dropFirst("--file=".count)))
        }
        if arguments.contains("--changes") { await showExampleChanges() }
        if arguments.contains("--conflict") { await showConflict() }
    }

    /// Edits the file in front, while an agent changes it too.
    private func showConflict() async {
        try? await Task.sleep(for: .seconds(1))
        guard let document = frontDocument else { return }
        let text = document.text
        await exampleServer?.change(
            file: document.path, to: text.replacing("Math.min", with: "smallest"))
        document.text = text.replacing("used", with: "spent")
        await document.save()
    }

    private static let connect: TransportFactory = {
        try WebSocketTransport(address: $0, fingerprint: $1)
    }

    @discardableResult
    private func add(_ server: SavedServer, connect: @escaping TransportFactory) -> ServerSession {
        let session = ServerSession(server: server, connect: connect)
        session.onNews = { [weak self, weak session] news in
            guard let self, let session else { return }
            notifications.show(news, from: session)
        }
        sessions.append(session)
        if server.id != exampleId, preferences.notifies { notifications.askForPermission() }
        if selectedServerId == nil { selectedServerId = server.id }
        session.start()
        return session
    }

    func openSettings(_ page: SettingsPage) {
        settingsPage = page
        wantsSettings = true
    }

    func select(_ server: SavedServer) {
        selectedServerId = server.id
    }

    func selectNextServer() {
        guard let index = sessions.firstIndex(where: { $0 === session }) else { return }
        selectedServerId = sessions[(index + 1) % sessions.count].server.id
    }

    /// A link can come from a web page, so it only fills in the form. The user decides.
    func openPairingLink(_ text: String) {
        pairing = PairingDraft(link: text)
    }

    func pair(with link: PairingLink) async throws {
        let name = Host.current().localizedName ?? "Mac"
        var server = try await SkipperCore.pair(
            with: link, deviceName: name, connect: Self.connect)
        // Pairing the same server again replaces the old key. Its open files stay open.
        let open = files.filter { $0.value.session.server.fingerprint == server.fingerprint }
        for session in sessions where session.server.fingerprint == server.fingerprint {
            server.name = session.server.name
            forget(session)
        }
        let session = add(server, connect: Self.connect)
        for (chatId, files) in open {
            files.move(to: session)
            self.files[chatId] = files
        }
        selectedServerId = server.id
        pairing = nil
        save()
    }

    func openExample() async {
        if let exampleId {
            selectedServerId = exampleId
            pairing = nil
            return
        }
        do {
            let example = try await ExampleServer.make()
            exampleId = example.saved.id
            exampleServer = example.server
            add(example.saved, connect: example.connect)
            selectedServerId = example.saved.id
            pairing = nil
        } catch {
            alert = "The example could not be opened. \(error.localizedDescription)"
        }
    }

    func rename(_ session: ServerSession, to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != session.server.name else { return }
        session.rename(to: name)
        save()
    }

    /// Asks the server to drop this Mac, and forgets the key either way.
    func remove(_ session: ServerSession) {
        Task {
            if session.status == .online {
                let command = Command.removeDevice(RemoveDevice(deviceId: session.server.deviceId))
                await session.perform(command)
            }
            forget(session)
            save()
            if sessions.isEmpty { pairing = PairingDraft() }
        }
    }

    private func forget(_ session: ServerSession) {
        session.stop()
        sessions.removeAll { $0 === session }
        files = files.filter { $0.value.session !== session }
        changes = changes.filter { $0.value.values.allSatisfy { $0.session !== session } }
        if session.server.id == exampleId { exampleId = nil }
        if selectedServerId == session.server.id {
            selectedServerId = sessions.first?.server.id
        }
    }

    private func save() {
        do {
            try file.save(sessions.map(\.server).filter { $0.id != exampleId })
        } catch {
            alert = "The list of servers could not be saved. \(error.localizedDescription)"
        }
    }

    private func reconnectOnWake() {
        Task { [weak self] in
            let wakes = NSWorkspace.shared.notificationCenter.notifications(
                named: NSWorkspace.didWakeNotification)
            for await _ in wakes.map({ _ in () }) {
                self?.sessions.forEach { $0.retryNow() }
            }
        }
    }

    // MARK: Chats

    /// Runs a command and shows why if the server says no.
    ///
    /// It goes to the server on screen, unless the command follows up on another one's answer.
    func perform(_ command: Command, on other: ServerSession? = nil) {
        guard let session = other ?? session else { return }
        Task {
            if case .failed(let failure) = await session.perform(command) {
                alert = failure.message
            }
        }
    }

    func changeDraft(in chatId: ChatId, _ change: (inout Draft) -> Void) {
        change(&drafts[chatId, default: Draft()])
    }

    /// Returns what went wrong, if anything.
    func createChat(
        on session: ServerSession, agentId: AgentId, settings: ChatSettings?, folder: String?,
        message: String
    ) async -> String? {
        let create = CreateChat(
            agentId: agentId, folder: folder, title: nil, projectId: nil, taskId: nil,
            settings: settings)
        switch await session.perform(.createChat(create)) {
        case .chatCreated(let created):
            destinations[session.server.id] = .chat(created.chatId)
            if !message.isEmpty { session.sendMessage(message, to: created.chatId) }
            return nil
        case .failed(let failure): return failure.message
        default: return nil
        }
    }

    // MARK: Projects

    /// Returns what went wrong, if anything. The settings are for the project's own chat.
    func createProject(
        _ create: CreateProject, settings: ChatSettings?, on session: ServerSession, message: String
    ) async -> String? {
        switch await session.perform(.createProject(create)) {
        case .projectCreated(let created):
            destinations[session.server.id] = .chat(created.chatId)
            // Before the message, so that the first answer already uses them.
            if let settings {
                let edit = EditChatSettings(chatId: created.chatId, settings: settings)
                if case .failed(let failure) = await session.perform(.editChatSettings(edit)) {
                    alert = failure.message
                }
            }
            if !message.isEmpty { session.sendMessage(message, to: created.chatId) }
            return nil
        case .failed(let failure): return failure.message
        default: return nil
        }
    }

    /// Returns what went wrong, if anything.
    func createTask(_ create: CreateTask, startsNow: Bool) async -> String? {
        guard let session else { return nil }
        switch await session.perform(.createTask(create)) {
        case .taskCreated(let created):
            if startsNow {
                perform(.startTask(StartTask(taskId: created.taskId, agentId: nil)), on: session)
            }
            return nil
        case .failed(let failure): return failure.message
        default: return nil
        }
    }

    /// Goes to the chat a task is worked on in, or to the list if it has none yet.
    func open(_ task: ProjectTask) {
        let chat = session?.overview.chats(of: task.id).first
        destination = chat.map { .chat($0.id) } ?? .tasks(task.projectId)
    }

    /// Merging cannot be undone, so it takes a second yes.
    func confirmMerge(_ pullRequest: PullRequest, with method: MergeMethod) {
        guard let details = pullRequest.details else { return }
        let how =
            switch method {
            case .merge: "with a merge commit"
            case .squash: "as one commit"
            case .rebase: "by rebasing"
            }
        confirmation = Confirmation(
            title: "Merge #\(pullRequest.number) into \(details.targetBranch)?",
            message:
                "“\(details.title)” goes into \(pullRequest.repository.name) \(how).",
            button: "Merge", isDestructive: false
        ) { [weak self] in
            self?.perform(
                .mergePullRequest(
                    MergePullRequest(
                        pullRequestId: pullRequest.id, commit: details.commit, method: method)))
        }
    }

    func confirmClose(_ task: ProjectTask, as closed: TaskClosure) {
        confirmation = Confirmation(
            title: closed == .done ? "Mark “\(task.title)” as done?" : "Cancel “\(task.title)”?",
            message: "Its chats are archived. You can open the task again later.",
            button: closed == .done ? "Mark as Done" : "Cancel Task",
            isDestructive: closed == .canceled
        ) { [weak self] in
            self?.perform(.closeTask(CloseTask(taskId: task.id, closed: closed)))
        }
    }
}

/// Small choices that belong to this Mac.
@MainActor @Observable
final class Preferences {
    private(set) var pinned: Set<ChatId>
    var notifies: Bool {
        didSet { UserDefaults.standard.set(notifies, forKey: "notifies") }
    }
    var playsSound: Bool {
        didSet { UserDefaults.standard.set(playsSound, forKey: "playsSound") }
    }
    var look: Look {
        didSet {
            UserDefaults.standard.set(look.rawValue, forKey: "look")
            look.apply()
        }
    }
    /// Return starts a new line in the message box, and only ⌘Return sends.
    var returnStartsLine: Bool {
        didSet { UserDefaults.standard.set(returnStartsLine, forKey: "returnStartsLine") }
    }
    private var layouts: [ChatId: PanelNode] = [:]
    /// The path of the app that also opens files.
    var editor: String? {
        didSet { UserDefaults.standard.set(editor, forKey: "editor") }
    }

    init() {
        notifies = UserDefaults.standard.object(forKey: "notifies") as? Bool ?? true
        playsSound = UserDefaults.standard.object(forKey: "playsSound") as? Bool ?? true
        pinned = Set(UserDefaults.standard.stringArray(forKey: "pinnedChats") ?? [])
        editor = UserDefaults.standard.string(forKey: "editor")
        look = UserDefaults.standard.string(forKey: "look").flatMap { Look(rawValue: $0) } ?? .dark
        returnStartsLine = UserDefaults.standard.bool(forKey: "returnStartsLine")
    }

    func togglePin(_ id: ChatId) {
        if pinned.remove(id) == nil { pinned.insert(id) }
        UserDefaults.standard.set(pinned.sorted(), forKey: "pinnedChats")
    }

    func layout(for id: ChatId) -> PanelNode {
        if let layout = layouts[id] { return layout }
        guard let data = UserDefaults.standard.data(forKey: "layout-\(id)")
        else { return .standard }
        return PanelNode.restored(from: data)
    }

    /// While a line is dragged, there is nothing to save yet.
    func setLayout(_ layout: PanelNode, for id: ChatId, isSaved: Bool = true) {
        layouts[id] = layout
        guard isSaved else { return }
        let key = "layout-\(id)"
        if layout == .standard {
            UserDefaults.standard.removeObject(forKey: key)
        } else if let data = try? JSONEncoder().encode(layout) {
            UserDefaults.standard.set(data, forKey: key)
        }
    }
}
