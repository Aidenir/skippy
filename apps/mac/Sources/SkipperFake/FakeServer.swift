#if canImport(CryptoKit)
    import CryptoKit
#else
    import Crypto
#endif
import Foundation
import SkipperCore
import SkipperProtocol

/// A server that follows docs/protocol.md, with an agent that types prepared answers.
///
/// It keeps everything in memory, and never runs a command or touches a file.
public actor FakeServer {
    public typealias ConnectionId = Int

    struct Connection {
        /// Nil ends the connection.
        let send: @Sendable (ServerMessage?) -> Void
        let sendFrame: @Sendable (TerminalFrame) -> Void
        /// The terminals it is attached to.
        var channels: [UInt32: TerminalId] = [:]
        let challenge: String
        var deviceId: DeviceId?
        var isSubscribed = false
    }

    private struct PairedDevice {
        let device: Device
        let key: P256.Signing.PublicKey
    }

    public nonisolated let name: String
    public nonisolated let fingerprint: String
    /// How long the agent waits between the pieces of its answer.
    private let pace: Duration

    private var codes: Set<String> = []
    private var devices: [DeviceId: PairedDevice] = [:]
    var connections: [ConnectionId: Connection] = [:]
    private var nextConnection = 1
    private var results: [CommandId: CommandOutcome] = [:]

    private let logId = "fake-\(UUID().uuidString)"
    private var log: [Event] = []
    private var seq: UInt64 = 0
    private var position: UInt64 = 0

    private(set) var chats: [ChatId: Chat] = [:]
    private var items: [ChatId: [Item]] = [:]
    private(set) var turns: [TurnId: Turn] = [:]
    private var requests: [RequestId: Request] = [:]
    var projects: [ProjectId: Project] = [:]
    var repositories: [RepositoryId: Repository] = [:]
    var tasks: [TaskId: ProjectTask] = [:]
    var tickets: [TicketId: Ticket] = [:]
    var pullRequests: [PullRequestId: PullRequest] = [:]
    var planLimits: [PlanLimits] = []
    var decisions: [DecisionId: Decision] = [:]
    var services: [ServiceId: Service] = [:]
    var files = FakeFiles()
    var terminals: [TerminalId: FakeTerminal] = [:]
    var webPages: [WebPageId: WebPage] = [:]
    var settings = ServerSettings(
        startFolder: nil, startFolders: [], defaultAgentId: nil, agentDefaults: [])
    var standingAnswers: [StandingAnswerId: StandingAnswer] = [:]
    var uploads: [AttachmentId: (attachment: Attachment, data: Data)] = [:]
    /// What the fake Linear has. A ticket moves to `tickets` when a project uses it.
    var linear: [Ticket] = []
    private var work: [ChatId: Task<Void, Never>] = [:]

    public static let agents = [
        Agent(
            id: "claude", name: "Claude",
            abilities: AgentAbilities(
                interrupt: true, steer: false, resume: true, attachments: true,
                editWaiting: true, planFirst: true),
            version: AgentVersion(installed: "2.1.4", tested: "2.1.4")),
        Agent(
            id: "codex", name: "Codex",
            abilities: AgentAbilities(
                interrupt: true, steer: false, resume: true, attachments: true,
                editWaiting: true, planFirst: true),
            version: AgentVersion(installed: "0.52.0", tested: "0.50.0")),
        Agent(
            id: "opencode", name: "OpenCode",
            abilities: AgentAbilities(
                interrupt: true, steer: true, resume: true, attachments: true,
                editWaiting: false, planFirst: false),
            version: AgentVersion(installed: "2.7.0", tested: "2.7.0")),
        Agent(
            id: "pi", name: "Pi",
            abilities: AgentAbilities(
                interrupt: true, steer: true, resume: true, attachments: true,
                editWaiting: false, planFirst: false),
            version: AgentVersion(installed: "1.12.0", tested: "1.12.0")),
    ]

    public init(name: String, fingerprint: String, pace: Duration = .milliseconds(60)) {
        self.name = name
        self.fingerprint = fingerprint
        self.pace = pace
    }

    // MARK: Connections

    /// A code that pairs one device.
    public func makePairingCode() -> String {
        let code = UUID().uuidString.lowercased()
        codes.insert(code)
        return code
    }

    public func connect(
        _ send: @escaping @Sendable (ServerMessage?) -> Void,
        frames: @escaping @Sendable (TerminalFrame) -> Void
    ) -> ConnectionId {
        let id = nextConnection
        nextConnection += 1
        let challenge = UUID().uuidString
        connections[id] = Connection(
            send: send, sendFrame: frames, challenge: challenge)
        send(
            .hello(
                Hello(
                    oldestProtocol: protocolVersion, newestProtocol: protocolVersion,
                    challenge: challenge)))
        return id
    }

    public func disconnect(_ id: ConnectionId) {
        connections[id] = nil
    }

    /// Cuts every connection, the way a restart does. The agents keep working.
    public func dropConnections() {
        for connection in connections.values { connection.send(nil) }
        connections = [:]
    }

    /// Returns whether the message made sense.
    public func receive(_ message: TransportMessage, from id: ConnectionId) -> Bool {
        switch message {
        case .text(let data):
            guard let message = try? JSONDecoder().decode(ClientMessage.self, from: data)
            else { return false }
            receive(message, from: id)
        case .binary(let data):
            guard let frame = TerminalFrame(data) else { return false }
            receive(frame, from: id)
        }
        return true
    }

    private func receive(_ message: ClientMessage, from id: ConnectionId) {
        guard let connection = connections[id] else { return }
        switch (message, connection.deviceId) {
        case (.pair(let pair), nil): register(pair, on: id)
        case (.signIn(let signIn), nil): check(signIn, on: id)
        case (.subscribe(let subscribe), .some) where !connection.isSubscribed:
            start(subscribe, on: id)
        case (.command(let call), .some):
            let outcome = results[call.id] ?? run(call.command)
            results[call.id] = outcome
            connection.send(.commandResult(CommandResult(id: call.id, outcome: outcome)))
        case (.query(let call), .some(let deviceId)):
            let outcome = answer(call.query, for: deviceId)
            connection.send(.queryResult(QueryResult(id: call.id, outcome: outcome)))
        case (.attachTerminal(let attach), .some): self.attach(attach, on: id)
        case (.detachTerminal(let detach), .some): self.detach(detach, on: id)
        default: refuse(id, .badMessage)
        }
    }

    private func refuse(_ id: ConnectionId, _ reason: RefusedReason) {
        guard let connection = connections.removeValue(forKey: id) else { return }
        connection.send(.refused(Refused(reason: reason)))
        connection.send(nil)
    }

    private func register(_ pair: Pair, on id: ConnectionId) {
        guard codes.remove(pair.code) != nil,
            let deviceId = try? addDevice(publicKey: pair.publicKey, name: pair.deviceName)
        else { return refuse(id, .pairingFailed) }
        connections[id]?.send(.paired(Paired(deviceId: deviceId)))
    }

    func addDevice(publicKey: String, name: String) throws -> DeviceId {
        let key = try P256.Signing.PublicKey(
            x963Representation: Data(base64Encoded: publicKey) ?? Data())
        let device = Device(
            id: UUID().uuidString, name: name, pairedAt: now, lastUsedAt: nil,
            isThisDevice: false)
        devices[device.id] = PairedDevice(device: device, key: key)
        return device.id
    }

    private func check(_ signIn: SignIn, on id: ConnectionId) {
        guard signIn.protocol == protocolVersion else { return refuse(id, .unsupportedProtocol) }
        guard let connection = connections[id], let paired = devices[signIn.deviceId],
            let data = Data(base64Encoded: signIn.signature),
            let signature = try? P256.Signing.ECDSASignature(derRepresentation: data)
        else { return refuse(id, .signInFailed) }
        let text = signInText(
            challenge: connection.challenge, fingerprint: fingerprint,
            deviceId: signIn.deviceId, protocolVersion: signIn.protocol)
        guard paired.key.isValidSignature(signature, for: Data(text.utf8)) else {
            return refuse(id, .signInFailed)
        }
        connections[id]?.deviceId = signIn.deviceId
        connection.send(
            .welcome(
                Welcome(
                    serverName: name, serverVersion: "fake", logId: logId, agents: Self.agents)))
    }

    private func start(_ subscribe: Subscribe, on id: ConnectionId) {
        connections[id]?.isSubscribed = true
        guard let send = connections[id]?.send else { return }
        if let after = subscribe.after, after.logId == logId, after.seq <= seq {
            for event in log where event.seq > after.seq { send(.event(event)) }
        } else {
            send(
                .snapshot(
                    Snapshot(
                        cursor: Cursor(logId: logId, seq: seq), chats: Array(chats.values),
                        runningTurns: turns.values.filter { $0.end == nil },
                        openRequests: requests.values.filter { $0.state == .open },
                        openDecisions: decisions.values.filter { $0.state == .open }, runningWork: items.values.joined().filter(\.isRunningWork), projects: Array(projects.values),
                        repositories: Array(repositories.values), tasks: Array(tasks.values),
                        tickets: Array(tickets.values),
                        pullRequests: Array(pullRequests.values), worktrees: [],
                        terminals: terminals.values.map(\.terminal),
                        planLimits: planLimits, webPages: Array(webPages.values),
                        services: Array(services.values),
                        standingAnswers: Array(standingAnswers.values), settings: settings)))
        }
        send(.caughtUp)
    }

    private func answer(_ query: Query, for deviceId: DeviceId) -> QueryOutcome {
        switch query {
        case .chatItems(let query):
            guard let all = items[query.chatId] else { return .failed(Self.noChat) }
            let older = all.filter { $0.position < query.before ?? .max }
                .sorted { $0.position < $1.position }
            let page = Array(older.suffix(Int(query.limit)))
            let turnIds = Set(page.compactMap(\.turnId))
            return .chatItems(
                ChatItems(
                    chatId: query.chatId, items: page,
                    turns: turns.values.filter { turnIds.contains($0.id) },
                    requests: requests.values.filter { request in
                        request.chatId == query.chatId
                            && (request.turnId.map(turnIds.contains) ?? false
                                || query.before == nil && request.state == .open)
                    }, hasMore: page.count < older.count))
        case .devices:
            return .devices(
                Devices(
                    devices: devices.values.map { paired in
                        Device(
                            id: paired.device.id, name: paired.device.name,
                            pairedAt: paired.device.pairedAt, lastUsedAt: nil,
                            isThisDevice: paired.device.id == deviceId)
                    }))
        case .findTickets(let query): return findTickets(query.text)
        case .findFolders(let query): return findFolders(query)
        case .listFolder(let query): return listFolder(query)
        case .readFile(let query): return readFile(query)
        case .changedFiles: return .changedFiles(Self.changedFiles)
        case .fileChange(let query): return Self.fileChange(query)
        case .search(let query): return search(query, in: items.values.flatMap { $0 })
        case .findFiles(let query): return .files(Self.findFiles(query))
        case .agentOptions(let query): return .agentOptions(Self.options(for: query.agentId))
        case .attachment(let query): return answer(query)
        }
    }

    // MARK: Commands

    private static let chatSettings = ChatSettings(model: nil, effort: nil, planFirst: false, fast: false)
    private static let noChat = Failure(reason: .notFound, message: "That chat does not exist.")
    static let notYet = Failure(
        reason: .unsupported, message: "The example server cannot do that yet.")

    private func run(_ command: Command) -> CommandOutcome {
        switch command {
        case .createChat(let create):
            guard let folder = create.folder ?? settings.startFolder else {
                return .failed(Failure(reason: .invalid, message: "Choose a start folder first."))
            }
            guard folder.hasPrefix("/") else {
                return .failed(
                    Failure(reason: .invalid, message: "The folder has to start with a slash."))
            }
            let id = addChat(
                title: create.title ?? "New chat", agentId: create.agentId,
                folder: folder, settings: create.settings)
            return .chatCreated(ChatCreated(chatId: id))
        case .editSettings(let edit): return editSettings(edit)
        case .editChatSettings(let edit):
            return change(edit.chatId) { $0.with(settings: edit.settings) }
        case .switchAgent(let change): return switchAgent(change)
        case .uploadAttachment(let upload): return receive(upload)
        case .editMessage(let edit): return self.edit(edit)
        case .removeMessage(let remove): return self.remove(remove)
        case .setStandingAnswer(let choice): return set(choice)
        case .removeStandingAnswer(let remove): return self.remove(remove)
        case .answerDecision(let answer): return self.answer(answer)
        case .continueAutomaticWork(let choice): return goOn(choice)
        case .createProject(let create): return createProject(create)
        case .editProject(let edit): return editProject(edit)
        case .addRepository(let add): return addRepository(add)
        case .cloneRepository(let clone): return cloneRepository(clone)
        case .removeRepository(let remove): return removeRepository(remove)
        case .trustRepository(let trust): return decide(trust)
        case .createTask(let create): return createTask(create)
        case .editTask(let edit): return editTask(edit)
        case .startTask(let start): return startTask(start)
        case .closeTask(let close): return closeTask(close)
        case .mergePullRequest(let merge): return mergePullRequest(merge)
        case .connectLinear, .disconnectLinear:
            let isConnected = command != .disconnectLinear
            set(
                Service(
                    id: .linear, state: isConnected ? .connected : .signedOut,
                    account: isConnected ? "you@example.com" : nil))
            return .done
        case .saveFile(let file): return saveFile(file)
        case .openTerminal(let open): return openTerminal(open)
        case .resizeTerminal(let resize): return resizeTerminal(resize)
        case .closeTerminal(let close): return closeTerminal(close)
        case .renameChat(let rename):
            return change(rename.chatId) { $0.with(title: rename.title) }
        case .archiveChat(let archive):
            return change(archive.chatId) { $0.with(archived: archive.archived) }
        case .sendMessage(let message):
            guard chats[message.chatId] != nil else { return .failed(Self.noChat) }
            let attachments = message.attachments.compactMap { uploads[$0]?.attachment }
            guard attachments.count == message.attachments.count else {
                return .failed(Failure(reason: .invalid, message: "A file was not uploaded."))
            }
            let item = send(message.text, attachments: attachments, to: message.chatId)
            return .messageSaved(MessageSaved(itemId: item.id))
        case .interrupt(let interrupt):
            guard stop(interrupt.chatId) else {
                return .failed(Failure(reason: .wrongState, message: "Nothing is running."))
            }
            return .done
        case .answerRequest(let answer):
            guard let request = requests[answer.requestId] else {
                return .failed(Failure(reason: .notFound, message: "That request does not exist."))
            }
            guard request.state == .open else {
                return .failed(Failure(reason: .wrongState, message: "That was already answered."))
            }
            set(request.with(state: .answered(answer.answer)))
            if !hasOpenRequest(request.chatId) { resume(in: request.chatId, after: answer.answer) }
            return .done
        case .removeDevice(let remove):
            guard devices.removeValue(forKey: remove.deviceId) != nil else {
                return .failed(Failure(reason: .notFound, message: "That device does not exist."))
            }
            for (id, connection) in connections where connection.deviceId == remove.deviceId {
                refuse(id, .deviceRemoved)
            }
            return .done
        default: return .failed(Self.notYet)
        }
    }

    /// Ends the running turn, if there is one.
    func stop(_ chatId: ChatId) -> Bool {
        guard let turn = turns.values.first(where: { $0.chatId == chatId && $0.end == nil })
        else { return false }
        work.removeValue(forKey: chatId)?.cancel()
        for request in requests.values where request.chatId == chatId && request.state == .open {
            set(request.with(state: .withdrawn))
        }
        end(turn, .interrupted)
        setStatus(.idle, of: chatId)
        takeOver(in: chatId)
        startWorking(in: chatId)
        return true
    }

    func hasOpenRequest(_ chatId: ChatId) -> Bool {
        requests.values.contains { $0.chatId == chatId && $0.state == .open }
    }

    func send(
        _ text: String, attachments: [Attachment] = [], to chatId: ChatId
    ) -> Item {
        let item = addItem(
            to: chatId, turnId: nil,
            .userMessage(
                UserMessage(
                    text: text, attachments: attachments, sender: .user, delivery: .waiting)))
        startWorking(in: chatId)
        return item
    }

    func waitingMessage(_ id: ItemId) -> (Item, UserMessage)? {
        for item in items.values.joined() where item.id == id {
            if case .userMessage(let message) = item.content, message.delivery == .waiting {
                return (item, message)
            }
        }
        return nil
    }

    func removeItem(_ item: Item) {
        items[item.chatId]?.removeAll { $0.id == item.id }
        publish(.itemRemoved(ItemRemoved(chatId: item.chatId, itemId: item.id)))
    }

    private func change(_ id: ChatId, _ edit: (Chat) -> Chat) -> CommandOutcome {
        guard let chat = chats[id] else { return .failed(Self.noChat) }
        set(edit(chat))
        return .done
    }

    // MARK: The agent

    /// Takes the oldest waiting message, unless a turn is running already.
    func startWorking(in chatId: ChatId) {
        guard !isWaitingForTrust(chatId) else { return setStatus(.needsYou, of: chatId) }
        guard !turns.values.contains(where: { $0.chatId == chatId && $0.end == nil }),
            let next = items[chatId]?.first(where: { item in
                if case .userMessage(let message) = item.content {
                    return message.delivery == .waiting
                }
                return false
            }), case .userMessage(let message) = next.content
        else { return }
        let turn = startTurn(in: chatId, by: .message)
        position += 1
        set(
            Item(
                id: next.id, chatId: chatId, turnId: turn.id, parentId: nil, position: position,
                createdAt: next.createdAt,
                content: .userMessage(
                    UserMessage(
                        text: message.text, attachments: message.attachments,
                        sender: message.sender, delivery: .delivered))))
        work[chatId] = Task { await reply(to: message.text, in: turn) }
    }

    private func reply(to text: String, in turn: Turn) async {
        let call = { (status: ToolStatus) in
            ItemContent.toolCall(
                ToolCall(
                    name: "Read", title: "Read README.md", kind: .read, status: status,
                    content: [], locations: [FileLocation(path: "README.md", line: nil)],
                    inputJson: nil, outputJson: nil))
        }
        let item = addItem(to: turn.chatId, turnId: turn.id, call(.running))
        try? await Task.sleep(for: pace * 10)
        if Task.isCancelled { return }
        set(item.with(content: call(.succeeded)))
        await write(
            """
            You wrote: “\(text)”

            This is the example server, so no agent runs and nothing on your Mac changes. \
            Pair a real server to put an agent to work.
            """, in: turn)
        finish(turn)
    }

    private func resume(in chatId: ChatId, after answer: Answer) {
        guard let turn = turns.values.first(where: { $0.chatId == chatId && $0.end == nil })
        else { return setStatus(.idle, of: chatId) }
        setStatus(.working, of: chatId)
        work[chatId] = Task {
            await write("Thanks, I’ll go on with that.", in: turn)
            finish(turn)
        }
    }

    private func write(_ text: String, in turn: Turn) async {
        let item = addItem(
            to: turn.chatId, turnId: turn.id,
            .agentMessage(AgentText(text: "", attachments: [], complete: false)))
        let words = text.split(separator: " ", omittingEmptySubsequences: false)
        for (index, word) in words.enumerated() {
            try? await Task.sleep(for: pace)
            if Task.isCancelled { break }
            append((index == 0 ? "" : " ") + word, to: item)
        }
        guard let index = items[turn.chatId]?.firstIndex(where: { $0.id == item.id }),
            case .agentMessage(let typed)? = items[turn.chatId]?[index].content
        else { return }
        let complete = AgentText(text: typed.text, attachments: [], complete: true)
        set(item.with(content: .agentMessage(complete)))
    }

    private func finish(_ turn: Turn) {
        if Task.isCancelled { return }
        work[turn.chatId] = nil
        end(turn, .finished)
        setStatus(.idle, of: turn.chatId)
        takeOver(in: turn.chatId)
        finishedWork(in: turn.chatId)
        startWorking(in: turn.chatId)
    }

    // MARK: State. Every change goes through the log.

    var now: Timestamp { Timestamp(Date()) }

    func publish(_ change: Change) {
        seq += 1
        let event = Event(seq: seq, at: now, change: change)
        log.append(event)
        for connection in connections.values where connection.isSubscribed {
            connection.send(.event(event))
        }
    }

    func set(_ chat: Chat) {
        chats[chat.id] = chat
        publish(.chat(chat))
        if let taskId = chat.taskId { refresh(taskId) }
    }

    func set(_ item: Item) {
        items[item.chatId, default: []].removeAll { $0.id == item.id }
        items[item.chatId, default: []].append(item)
        publish(.item(item))
    }

    private func set(_ request: Request) {
        requests[request.id] = request
        publish(.request(request))
    }

    private func append(_ text: String, to item: Item) {
        guard let index = items[item.chatId]?.firstIndex(where: { $0.id == item.id }),
            case .agentMessage(let message)? = items[item.chatId]?[index].content
        else { return }
        items[item.chatId]?[index] = item.with(
            content: .agentMessage(
                AgentText(text: message.text + text, attachments: [], complete: false)))
        publish(.textAppended(TextAppended(chatId: item.chatId, itemId: item.id, text: text)))
    }

    func setStatus(_ status: ChatStatus, of chatId: ChatId) {
        if let chat = chats[chatId] { set(chat.with(status: status)) }
    }

    func end(_ turn: Turn, _ reason: TurnEndReason) {
        let ended = turn.ended(TurnEnd(reason: reason, at: now, message: nil))
        turns[turn.id] = ended
        publish(.turn(ended))
    }

    // MARK: Filling in examples

    @discardableResult
    func addChat(
        title: String, agentId: AgentId, folder: String, projectId: ProjectId? = nil,
        taskId: TaskId? = nil, updatedAt: Timestamp? = nil, context: ContextUsage? = nil,
        settings: ChatSettings? = nil
    ) -> ChatId {
        let id = UUID().uuidString
        let usual = self.settings.agentDefaults.first { $0.agentId == agentId }?.settings
        items[id] = []
        set(
            Chat(
                id: id, projectId: projectId, taskId: taskId, title: title, agentId: agentId,
                nextAgentId: nil, settings: settings ?? usual ?? Self.chatSettings, folder: folder,
                status: .idle, archived: false, context: context, createdAt: updatedAt ?? now,
                updatedAt: updatedAt ?? now))
        return id
    }

    @discardableResult
    func addItem(
        to chatId: ChatId, turnId: TurnId?, parentId: ItemId? = nil, _ content: ItemContent
    ) -> Item {
        position += 1
        let item = Item(
            id: UUID().uuidString, chatId: chatId, turnId: turnId, parentId: parentId,
            position: position, createdAt: now, content: content)
        set(item)
        return item
    }

    @discardableResult
    func startTurn(in chatId: ChatId, by start: TurnStart) -> Turn {
        let turn = Turn(
            id: UUID().uuidString, chatId: chatId,
            agentId: chats[chatId]?.agentId ?? Self.agents[0].id, startedBy: start,
            startedAt: now, end: nil)
        turns[turn.id] = turn
        publish(.turn(turn))
        setStatus(.working, of: chatId)
        return turn
    }

    func ask(_ content: RequestContent, in turn: Turn, subagentId: ItemId? = nil) {
        set(
            Request(
                id: UUID().uuidString, chatId: turn.chatId, turnId: turn.id,
                subagentId: subagentId, toolCallId: nil, createdAt: now, content: content,
                state: .open))
        setStatus(.needsYou, of: turn.chatId)
    }
}

extension Chat {
    func with(
        title: String? = nil, status: ChatStatus? = nil, archived: Bool? = nil,
        settings: ChatSettings? = nil
    ) -> Chat {
        Chat(
            id: id, projectId: projectId, taskId: taskId, title: title ?? self.title,
            agentId: agentId, nextAgentId: nextAgentId,
            settings: settings ?? self.settings, folder: folder,
            status: status ?? self.status,
            archived: archived ?? self.archived,
            context: context, createdAt: createdAt, updatedAt: updatedAt)
    }
}

extension Request {
    fileprivate func with(state: RequestState) -> Request {
        Request(
            id: id, chatId: chatId, turnId: turnId, subagentId: subagentId,
            toolCallId: toolCallId, createdAt: createdAt, content: content, state: state)
    }
}

extension Turn {
    fileprivate func ended(_ end: TurnEnd) -> Turn {
        Turn(
            id: id, chatId: chatId, agentId: agentId, startedBy: startedBy,
            startedAt: startedAt, end: end)
    }
}
