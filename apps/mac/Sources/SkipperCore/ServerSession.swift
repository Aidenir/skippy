import Foundation
import Observation
import SkipperProtocol

/// Holds one chat's items, so that streaming text only redraws that chat.
@MainActor @Observable
public final class ChatTimeline {
    public internal(set) var timeline: Timeline?
    public internal(set) var isLoading = false
    public internal(set) var failure: String?
}

/// A message the server has not confirmed yet.
public struct OutgoingMessage: Identifiable, Equatable, Sendable {
    public let id: CommandId
    public let chatId: ChatId
    public let text: String
    public let attachments: [Attachment]
    /// Set when the server has saved it. It then shows up as an item.
    public internal(set) var itemId: ItemId?
    public internal(set) var failure: String?
}

/// Why a search gave nothing, in words for the user.
public struct SearchFailure: Error, Equatable {
    public let message: String

    public init(message: String) { self.message = message }
}

/// Stays connected to one server and keeps up with it.
@MainActor @Observable
public final class ServerSession {
    public enum Status: Equatable {
        case connecting
        case online
        /// Tries again by itself.
        case offline(String)
        /// Trying again would not help.
        case stopped(String)
    }

    public static let pageSize: UInt32 = 100
    private static let shortestDelay = 0.5
    private static let longestDelay = 30.0

    public private(set) var server: SavedServer
    public private(set) var status = Status.connecting
    public private(set) var agents: [Agent] = []
    /// Missing until the first connection.
    public private(set) var serverVersion: String?
    public private(set) var overview = Overview()
    public private(set) var outgoing: [OutgoingMessage] = []

    /// Hears about news as it happens, and not about what was missed while offline.
    @ObservationIgnored public var onNews: ((News) -> Void)?
    @ObservationIgnored private let connect: TransportFactory
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var pause: Task<Void, Never>?
    @ObservationIgnored private var transport: (any Transport)?
    @ObservationIgnored private var cursor: Cursor?
    @ObservationIgnored private var timelines: [ChatId: ChatTimeline] = [:]
    @ObservationIgnored private var openChats: Set<ChatId> = []
    @ObservationIgnored private var commands: [PendingCommand] = []
    @ObservationIgnored private var queries: [QueryId: ChatItemsQuery] = [:]
    @ObservationIgnored var terminals = TerminalChannels()
    @ObservationIgnored private var searches: [QueryId: (QueryOutcome) -> Void] = [:]

    private struct PendingCommand {
        let call: CommandCall
        let finish: (CommandOutcome) -> Void
    }

    public init(server: SavedServer, connect: @escaping TransportFactory) {
        self.server = server
        self.connect = connect
    }

    /// The name belongs to this app. The server and other devices keep theirs.
    public func rename(to name: String) {
        server.name = name
    }

    // MARK: Connection

    public func start() {
        guard task == nil else { return }
        task = Task { await run() }
    }

    public func stop() {
        task?.cancel()
        task = nil
        transport?.close()
        for command in commands {
            command.finish(.failed(Self.notConnected))
        }
        commands = []
    }

    /// Skips the wait before the next attempt, for example when the Mac wakes up.
    public func retryNow() {
        pause?.cancel()
    }

    private func run() async {
        var delay = Self.shortestDelay
        while !Task.isCancelled {
            do {
                try await stayConnected()
            } catch {
                if Task.isCancelled { return }
                // A connection that worked starts over with the shortest wait.
                if status == .online { delay = Self.shortestDelay }
                if Self.isFinal(error) {
                    status = .stopped(describe(error))
                    failCommands(describe(error))
                    return
                }
                status = .offline(describe(error))
            }
            let wait = Task { [delay] in _ = try? await Task.sleep(for: .seconds(delay)) }
            pause = wait
            await withTaskCancellationHandler { await wait.value } onCancel: { wait.cancel() }
            if wait.isCancelled { delay = Self.shortestDelay }
            delay = min(delay * 2, Self.longestDelay)
        }
    }

    private static func isFinal(_ error: any Error) -> Bool {
        switch error {
        case TransportError.badAddress, TransportError.wrongServer,
            ConnectError.serverTooOld, ConnectError.serverTooNew:
            true
        case ConnectError.refused(let reason): reason != .badMessage
        default: false
        }
    }

    private func stayConnected() async throws {
        let transport = try connect(server.address, server.fingerprint)
        defer {
            transport.close()
            disconnected()
        }
        try await withTaskCancellationHandler {
            try await follow(transport)
        } onCancel: {
            transport.close()
        }
    }

    private func follow(_ transport: any Transport) async throws {
        let fingerprint = try await transport.open()
        let hello = try await transport.receiveHello()
        let welcome = try await transport.signIn(
            hello, fingerprint: fingerprint, deviceId: server.deviceId, key: server.key)
        try Task.checkCancellation()
        agents = welcome.agents
        serverVersion = welcome.serverVersion
        self.transport = transport
        transport.send(.subscribe(Subscribe(after: cursor)))
        // The server ignores the ones it already did, because they keep their ids.
        for command in commands { transport.send(.command(command.call)) }
        while true {
            switch try await transport.receive() {
            case .text(let data):
                try handle(JSONDecoder().decode(ServerMessage.self, from: data))
            case .binary(let frame): showTerminal(frame)
            }
        }
    }

    private func disconnected() {
        transport = nil
        terminals.disconnected()
        queries = [:]
        let waiting = searches.values
        searches = [:]
        for finish in waiting { finish(.failed(Self.notConnected)) }
        for timeline in timelines.values { timeline.isLoading = false }
    }

    private func handle(_ message: ServerMessage) throws {
        switch message {
        case .snapshot(let snapshot): replaceEverything(with: snapshot)
        case .event(let event): apply(event)
        case .caughtUp:
            status = .online
            for chatId in openChats { loadIfNeeded(chatId) }
            startTerminals()
        case .commandResult(let result): finish(result)
        case .queryResult(let result): finish(result)
        case .refused(let refused): throw ConnectError.refused(refused.reason)
        case .terminalDetached(let detached): terminalDetached(detached)
        case .hello, .paired, .welcome: throw ConnectError.unexpectedMessage
        }
    }

    // MARK: Changes from the server

    private func replaceEverything(with snapshot: Snapshot) {
        cursor = snapshot.cursor
        overview = Overview(snapshot)
        for timeline in timelines.values { timeline.timeline?.isStale = true }
    }

    private func apply(_ event: Event) {
        guard let cursor, event.seq > cursor.seq else { return }
        self.cursor = Cursor(logId: cursor.logId, seq: event.seq)
        let news = status == .online ? overview.news(in: event.change) : nil
        overview.apply(event.change)
        if let news { onNews?(news) }
        switch event.change {
        case .turn(let turn): timelines[turn.chatId]?.timeline?.update(turn)
        case .request(let request): timelines[request.chatId]?.timeline?.update(request)
        case .item(let item):
            timelines[item.chatId]?.timeline?.update(item)
            outgoing.removeAll { $0.itemId == item.id }
        case .itemRemoved(let gone): timelines[gone.chatId]?.timeline?.remove(gone.itemId)
        case .textAppended(let change): timelines[change.chatId]?.timeline?.append(change)
        default: break
        }
    }

    /// The plan limits of this server's agents, in the order the server lists the agents.
    public var usage: [AgentUsage] {
        agents.compactMap { agent in
            overview.planLimits[agent.id].map { AgentUsage($0, name: agent.name) }
        }
    }

    // MARK: Chats

    public func timeline(for chatId: ChatId) -> ChatTimeline {
        if let timeline = timelines[chatId] { return timeline }
        let timeline = ChatTimeline()
        timelines[chatId] = timeline
        return timeline
    }

    /// Loads a chat, and keeps it loaded.
    public func open(_ chatId: ChatId) {
        openChats.insert(chatId)
        if status == .online { loadIfNeeded(chatId) }
    }

    public func loadOlder(_ chatId: ChatId) {
        guard let timeline = timelines[chatId]?.timeline, timeline.hasMore,
            let oldest = timeline.items.first
        else { return }
        load(chatId, before: oldest.position)
    }

    private func loadIfNeeded(_ chatId: ChatId) {
        let timeline = self.timeline(for: chatId).timeline
        if timeline == nil || timeline?.isStale == true { load(chatId, before: nil) }
    }

    private func load(_ chatId: ChatId, before: UInt64?) {
        let holder = self.timeline(for: chatId)
        guard let transport, !holder.isLoading else { return }
        holder.isLoading = true
        holder.failure = nil
        let query = ChatItemsQuery(chatId: chatId, before: before, limit: Self.pageSize)
        let id = UUID().uuidString
        queries[id] = query
        transport.send(.query(QueryCall(id: id, query: .chatItems(query))))
    }

    private func finish(_ result: QueryResult) {
        if let search = searches.removeValue(forKey: result.id) { return search(result.outcome) }
        guard let query = queries.removeValue(forKey: result.id) else { return }
        let holder = self.timeline(for: query.chatId)
        holder.isLoading = false
        switch result.outcome {
        case .chatItems(let page):
            if query.before == nil {
                holder.timeline = Timeline(page)
                let loaded = Set(page.items.map(\.id))
                outgoing.removeAll { $0.itemId.map(loaded.contains) ?? false }
            } else {
                holder.timeline?.addOlder(page)
            }
        case .failed(let failure): holder.failure = failure.message
        default: break
        }
    }

    // MARK: Questions

    private static let notConnected = Failure(reason: .wrongState, message: "Not connected.")

    /// Asks the server something, and waits for the answer.
    func ask(_ query: Query) async -> QueryOutcome {
        await withCheckedContinuation { continuation in
            guard let transport else {
                return continuation.resume(returning: .failed(Self.notConnected))
            }
            let id = UUID().uuidString
            searches[id] = { continuation.resume(returning: $0) }
            transport.send(.query(QueryCall(id: id, query: query)))
        }
    }

    /// Looks for tickets in Linear. Empty text lists the user's own open ones.
    public func findTickets(_ text: String) async -> Result<[Ticket], SearchFailure> {
        switch await ask(.findTickets(FindTicketsQuery(text: text, limit: 20))) {
        case .tickets(let found): return .success(found.tickets)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .success([])
        }
    }

    // MARK: Commands

    /// Sends a command, again after a reconnect if needed, and waits for its result.
    @discardableResult
    public func perform(_ command: Command) async -> CommandOutcome {
        await withCheckedContinuation { continuation in
            enqueue(CommandCall(id: UUID().uuidString, command: command)) {
                continuation.resume(returning: $0)
            }
        }
    }

    /// Shows the message at once and marks it if it could not be sent.
    public func sendMessage(
        _ text: String, attachments: [Attachment] = [], to chatId: ChatId
    ) {
        let id = UUID().uuidString
        outgoing.append(
            OutgoingMessage(id: id, chatId: chatId, text: text, attachments: attachments))
        let command = Command.sendMessage(
            SendMessage(chatId: chatId, text: text, attachments: attachments.map(\.id)))
        enqueue(CommandCall(id: id, command: command)) { [weak self] outcome in
            self?.finishMessage(id, outcome)
        }
    }

    public func discard(_ message: OutgoingMessage) {
        outgoing.removeAll { $0.id == message.id }
    }

    private func finishMessage(_ id: CommandId, _ outcome: CommandOutcome) {
        guard let index = outgoing.firstIndex(where: { $0.id == id }) else { return }
        switch outcome {
        case .messageSaved(let saved):
            let items = timelines[outgoing[index].chatId]?.timeline?.items ?? []
            if items.contains(where: { $0.id == saved.itemId }) {
                outgoing.remove(at: index)
            } else {
                outgoing[index].itemId = saved.itemId
            }
        case .failed(let failure): outgoing[index].failure = failure.message
        default: outgoing.remove(at: index)
        }
    }

    func enqueue(
        _ call: CommandCall, finish: @escaping (CommandOutcome) -> Void
    ) {
        if case .stopped(let reason) = status {
            return finish(.failed(Failure(reason: .wrongState, message: reason)))
        }
        commands.append(PendingCommand(call: call, finish: finish))
        transport?.send(.command(call))
    }

    // MARK: Terminals

    func send(_ message: ClientMessage) {
        transport?.send(message)
    }

    func send(_ frame: TerminalFrame) {
        transport?.send(.binary(frame.encoded()))
    }

    private func finish(_ result: CommandResult) {
        guard let index = commands.firstIndex(where: { $0.call.id == result.id }) else { return }
        commands.remove(at: index).finish(result.outcome)
    }

    private func failCommands(_ reason: String) {
        let waiting = commands
        commands = []
        for command in waiting {
            command.finish(.failed(Failure(reason: .wrongState, message: reason)))
        }
    }
}
