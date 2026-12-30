import AppKit
import SkipperCore
import SkipperFake
import SkipperProtocol
import SwiftUI

/// What the main part of the window shows.
enum Destination: Hashable {
    case chat(ChatId)
    case needsYou
    case allChats
}

enum Sheet: Identifiable, Equatable {
    case newChat
    case rename(Chat)

    var id: String {
        switch self {
        case .newChat: "newChat"
        case .rename(let chat): chat.id
        }
    }
}

/// Something that only happens after a second yes.
struct Confirmation {
    let title: String
    let message: String
    let button: String
    let run: @MainActor () -> Void
}

@MainActor @Observable
final class AppModel {
    private(set) var sessions: [ServerSession] = []
    private(set) var selectedServerId: UUID?
    private var destinations: [UUID: Destination] = [:]

    /// The pairing screen covers the window while this is set.
    var pairing: PairingDraft?
    var sheet: Sheet?
    var confirmation: Confirmation?
    /// Something went wrong that belongs to no other place.
    var alert: String?
    var showsSidebar = true
    var showsChatSidebar = true
    var drafts: [ChatId: String] = [:]
    let preferences = Preferences()

    @ObservationIgnored private let file = ServerFile.standard
    @ObservationIgnored private var started = false
    @ObservationIgnored private var exampleId: UUID?

    var session: ServerSession? {
        sessions.first { $0.server.id == selectedServerId }
    }

    var destination: Destination? {
        get { selectedServerId.flatMap { destinations[$0] } ?? firstChat }
        set {
            guard let selectedServerId else { return }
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

    // MARK: Servers

    func start(arguments: [String]) async {
        guard !started else { return }
        started = true
        reconnectOnWake()
        if arguments.contains("--example") {
            await openExample()
            if arguments.contains("--pairing") { pairing = PairingDraft() }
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

    private static let connect: TransportFactory = {
        try WebSocketTransport(address: $0, fingerprint: $1)
    }

    private func add(_ server: SavedServer, connect: @escaping TransportFactory) {
        let session = ServerSession(server: server, connect: connect)
        sessions.append(session)
        if selectedServerId == nil { selectedServerId = server.id }
        session.start()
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
        let server = try await SkipperCore.pair(
            with: link, deviceName: name, connect: Self.connect)
        // Pairing the same server again replaces the old key.
        for session in sessions where session.server.fingerprint == server.fingerprint {
            forget(session)
        }
        add(server, connect: Self.connect)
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
            add(example.saved, connect: example.connect)
            session(example.saved.id)?.extras = example.extras
            selectedServerId = example.saved.id
            pairing = nil
        } catch {
            alert = "The example could not be opened. \(error.localizedDescription)"
        }
    }

    private func session(_ id: UUID) -> ServerSession? {
        sessions.first { $0.server.id == id }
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
    func perform(_ command: Command) {
        guard let session else { return }
        Task {
            if case .failed(let failure) = await session.perform(command) {
                alert = failure.message
            }
        }
    }

    /// Returns what went wrong, if anything.
    func createChat(agentId: AgentId, folder: String, message: String) async -> String? {
        guard let session else { return nil }
        let create = CreateChat(
            agentId: agentId, folder: folder, title: nil, projectId: nil, taskId: nil,
            settings: nil)
        switch await session.perform(.createChat(create)) {
        case .chatCreated(let created):
            destinations[session.server.id] = .chat(created.chatId)
            if !message.isEmpty { session.sendMessage(message, to: created.chatId) }
            return nil
        case .failed(let failure): return failure.message
        default: return nil
        }
    }
}

/// Small choices that belong to this Mac.
@MainActor @Observable
final class Preferences {
    private(set) var pinned: Set<ChatId>

    init() {
        pinned = Set(UserDefaults.standard.stringArray(forKey: "pinnedChats") ?? [])
    }

    func togglePin(_ id: ChatId) {
        if pinned.remove(id) == nil { pinned.insert(id) }
        UserDefaults.standard.set(pinned.sorted(), forKey: "pinnedChats")
    }

    func layout(for id: ChatId) -> PanelNode {
        guard let data = UserDefaults.standard.data(forKey: "layout-\(id)"),
            let layout = try? JSONDecoder().decode(PanelNode.self, from: data)
        else { return .standard }
        return layout
    }
}
