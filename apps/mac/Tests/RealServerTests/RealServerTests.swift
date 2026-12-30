import Foundation
import SkipperCore
import SkipperProtocol
import Testing

private let program = ProcessInfo.processInfo.environment["SKIPPER_SERVER"]

private struct ServerError: Error, CustomStringConvertible {
    let description: String
}

/// The server from crates/server, with its agent that acts without a model.
private final class RealServer {
    private let program: URL
    private let folder = FileManager.default.temporaryDirectory
        .appending(path: "skipper-\(UUID().uuidString.prefix(8))")
    private var process: Process?
    /// Stays the same when the server is started again, so that the app finds it.
    private var address = "127.0.0.1:0"

    init(program: String) {
        self.program = URL(filePath: program)
    }

    deinit {
        kill()
        try? FileManager.default.removeItem(at: folder)
    }

    private func command(_ arguments: [String]) -> Process {
        let process = Process()
        process.executableURL = program
        process.arguments = ["--data-dir", folder.path] + arguments
        process.environment = ProcessInfo.processInfo.environment
            .merging(["SKIPPER_FAKE_DELAY_MS": "50"]) { $1 }
        return process
    }

    func start() throws {
        let agent = program.deletingLastPathComponent().appending(path: "skipper-fake-agent")
        let process = command(["run", "--listen", address, "--fake-agent", agent.path])
        try process.run()
        self.process = process
    }

    /// Ends it the hard way, with no time to clean up.
    func kill() {
        guard let process else { return }
        Darwin.kill(process.processIdentifier, SIGKILL)
        process.waitUntilExit()
        self.process = nil
    }

    func pairingLink(isolation: isolated (any Actor)? = #isolation) async throws -> PairingLink {
        for _ in 0..<50 {
            let process = command(["pair"])
            let output = Pipe()
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            try process.run()
            let data = try output.fileHandleForReading.readToEnd() ?? Data()
            process.waitUntilExit()
            if let link = PairingLink(String(decoding: data, as: UTF8.self)) {
                address = link.address
                return link
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        throw ServerError(description: "The server gave no pairing link")
    }
}

@MainActor
private func wait(for what: String, until condition: () -> Bool) async throws {
    for _ in 0..<2000 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(10))
    }
    throw ServerError(description: "Waited too long for \(what)")
}

@MainActor @Suite(.enabled(if: program != nil)) struct RealServerTests {
    private let connect: TransportFactory = {
        try WebSocketTransport(address: $0, fingerprint: $1)
    }

    private func startedSession(on server: RealServer) async throws -> (ServerSession, ChatId) {
        try server.start()
        let saved = try await pair(
            with: server.pairingLink(), deviceName: "Test", key: .makeSoftware(), connect: connect
        )
        let session = ServerSession(server: saved, connect: connect)
        session.start()
        try await wait(for: "the connection") { session.status == .online }
        let create = CreateChat(
            agentId: "fake", folder: NSHomeDirectory(), title: nil, projectId: nil, taskId: nil,
            settings: nil)
        guard case .chatCreated(let created) = await session.perform(.createChat(create)) else {
            throw ServerError(description: "The chat was not created")
        }
        session.open(created.chatId)
        return (session, created.chatId)
    }

    private func items(_ session: ServerSession, _ chatId: ChatId) -> [Item] {
        session.timeline(for: chatId).timeline?.items ?? []
    }

    private func said(_ session: ServerSession, _ chatId: ChatId) -> String {
        items(session, chatId).compactMap {
            if case .agentMessage(let message) = $0.content { message.text } else { nil }
        }.joined()
    }

    @Test func aChatContinuesAfterTheServerIsKilledMidAnswer() async throws {
        let server = RealServer(program: try #require(program))
        let (session, chatId) = try await startedSession(on: server)
        defer { session.stop() }

        session.sendMessage("count 60", to: chatId)
        try await wait(for: "the first numbers") { said(session, chatId).contains("5 ") }
        #expect(!said(session, chatId).contains("60 "))
        server.kill()
        try await wait(for: "the app to notice") { session.status != .online }
        try server.start()

        try await wait(for: "the whole answer") {
            session.overview.chats[chatId]?.status == .idle
                && said(session, chatId).contains("messages.")
        }
        let numbers = (1...60).map { "\($0) " }.joined()
        #expect(said(session, chatId).hasPrefix(numbers))

        // What the app pieced together is what the server has.
        let fresh = ServerSession(server: session.server, connect: connect)
        fresh.start()
        defer { fresh.stop() }
        fresh.open(chatId)
        try await wait(for: "a fresh load") { !items(fresh, chatId).isEmpty }
        #expect(items(fresh, chatId) == items(session, chatId))
    }

    @Test func aSubagentAsksAndStaysInTheHistory() async throws {
        let server = RealServer(program: try #require(program))
        let (session, chatId) = try await startedSession(on: server)
        defer { session.stop() }

        session.sendMessage("subagent", to: chatId)
        try await wait(for: "the request") { !session.overview.requests(in: chatId).isEmpty }
        let request = try #require(session.overview.requests(in: chatId).first)
        #expect(request.subagentId != nil)
        let answer = Answer.permission(PermissionAnswer(optionId: "yes", note: nil))
        let outcome = await session.perform(
            .answerRequest(AnswerRequest(requestId: request.id, answer: answer)))
        #expect(outcome == .done)
        try await wait(for: "the end") { session.overview.chats[chatId]?.status == .idle }

        let rows = session.timeline(for: chatId).timeline?.rows ?? []
        #expect(
            rows.contains {
                if case .answered(_, let given) = $0 { given == answer } else { false }
            })
        #expect(
            rows.contains {
                if case .subagent(_, _, let inner) = $0 { !inner.isEmpty } else { false }
            })
    }
}
