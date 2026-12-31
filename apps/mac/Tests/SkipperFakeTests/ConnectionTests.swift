import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

private struct TimedOut: Error {}

@MainActor
private func wait(until condition: () -> Bool) async throws {
    for _ in 0..<1000 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(10))
    }
    throw TimedOut()
}

#if canImport(Network)

private let connect: TransportFactory = {
    try WebSocketTransport(address: $0, fingerprint: $1)
}

/// These go through the real connection, with TLS and WebSocket.
@MainActor @Suite struct ConnectionTests {
    let listener: Listener

    init() throws {
        listener = try Listener(name: "Test server", pace: .milliseconds(5))
    }

    private func pairedSession() async throws -> (ServerSession, ChatId) {
        let address = try await listener.start()
        let chatId = await listener.server.addChat(
            title: "Chat", agentId: "claude", folder: "/work")
        let link = try #require(PairingLink(await listener.pairingLink(at: address)))
        let server = try await pair(
            with: link, deviceName: "Test", key: .makeSoftware(), connect: connect)
        #expect(server.name == "Test server")
        let session = ServerSession(server: server, connect: connect)
        session.start()
        try await wait { session.status == .online }
        return (session, chatId)
    }

    private func answers(_ session: ServerSession, _ chatId: ChatId) -> [AgentText] {
        (session.timeline(for: chatId).timeline?.items ?? []).compactMap {
            if case .agentMessage(let message) = $0.content { message } else { nil }
        }
    }

    @Test func aServerKeepsItsNewName() async throws {
        let (session, _) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        session.rename(to: "Under the desk")

        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = ServerFile(url: folder.appending(path: "servers.json"))
        try file.save([session.server])
        #expect(try file.load().map(\.name) == ["Under the desk"])
        #expect(session.status == .online)
    }

    @Test func aMessageGetsAnAnswer() async throws {
        let (session, chatId) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        #expect(session.overview.chats[chatId]?.title == "Chat")
        #expect(session.agents == FakeServer.agents)

        session.open(chatId)
        session.sendMessage("Hello", to: chatId)
        #expect(session.outgoing.map(\.text) == ["Hello"])
        try await wait { answers(session, chatId).first?.complete == true }
        #expect(answers(session, chatId).first?.text.contains("You wrote: “Hello”") == true)
        #expect(session.outgoing.isEmpty)
        try await wait { session.overview.chats[chatId]?.status == .idle }
        #expect(session.overview.runningTurns.isEmpty)
    }

    @Test func aLostConnectionLosesNothing() async throws {
        let (session, chatId) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        session.open(chatId)
        session.sendMessage("Hello", to: chatId)
        try await wait { answers(session, chatId).first?.text.isEmpty == false }
        await listener.server.dropConnections()
        try await wait { session.status != .online }
        session.sendMessage("Still there?", to: chatId)

        try await wait { answers(session, chatId).filter(\.complete).count == 2 }
        // What the app pieced together is what a fresh load gives.
        let fresh = ServerSession(server: session.server, connect: connect)
        fresh.start()
        fresh.open(chatId)
        defer { fresh.stop() }
        try await wait { fresh.timeline(for: chatId).timeline != nil }
        #expect(
            fresh.timeline(for: chatId).timeline?.items
                == session.timeline(for: chatId).timeline?.items)
    }

    @Test func terminalBytesGoBothWays() async throws {
        let (session, _) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        let id = try #require(await listener.server.addTerminal(at: .folder("/work")))
        try await wait { session.overview.terminals[id] != nil }
        var text = ""
        let attachment = session.attach(to: id) {
            text += String(decoding: $0.bytes, as: UTF8.self)
        }
        attachment.resize(to: .standard)
        try await wait { text.hasSuffix("$ ") }
        attachment.send(Data("ls\r".utf8))
        try await wait { text.contains("ls: not run") }
    }

    @Test func requestsAreAnswered() async throws {
        let (session, chatId) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        session.open(chatId)
        let turn = await listener.server.startTurn(in: chatId, by: .message)
        await listener.server.ask(
            .permission(
                Permission(
                    title: "Go on?",
                    options: [PermissionOption(id: "yes", label: "Yes", kind: .allowOnce, lasting: nil)])),
            in: turn)
        try await wait { session.overview.requests(in: chatId).count == 1 }
        let request = try #require(session.overview.requests(in: chatId).first)
        let answer = Answer.permission(PermissionAnswer(optionId: "yes", note: nil))
        let command = Command.answerRequest(AnswerRequest(requestId: request.id, answer: answer))
        #expect(await session.perform(command) == .done)
        try await wait { session.overview.openRequests.isEmpty }
        try await wait {
            session.timeline(for: chatId).timeline?.requests[request.id]?.state
                == .answered(answer)
        }
        guard case .failed(let failure) = await session.perform(command) else {
            Issue.record("A second answer was accepted")
            return
        }
        #expect(failure.reason == .wrongState)
    }

    @Test func aRemovedDeviceStaysOut() async throws {
        let (session, _) = try await pairedSession()
        defer { session.stop(); listener.stop() }
        _ = await session.perform(
            .removeDevice(RemoveDevice(deviceId: session.server.deviceId)))
        try await wait {
            if case .stopped = session.status { true } else { false }
        }
    }

    @Test func anotherCertificateIsRefusedBeforeTheCodeIsSent() async throws {
        let address = try await listener.start()
        defer { listener.stop() }
        let text = await listener.pairingLink(at: address)
        let wrong = text.replacingOccurrences(
            of: listener.server.fingerprint, with: String(repeating: "0", count: 64))
        await #expect(throws: TransportError.wrongServer) {
            try await pair(
                with: #require(PairingLink(wrong)), deviceName: "Test", key: .makeSoftware(),
                connect: connect)
        }
        // The code still works, so the server never saw it.
        _ = try await pair(
            with: #require(PairingLink(text)), deviceName: "Test", key: .makeSoftware(),
            connect: connect)
        await #expect(throws: ConnectError.refused(.pairingFailed)) {
            try await pair(
                with: #require(PairingLink(text)), deviceName: "Test", key: .makeSoftware(),
                connect: connect)
        }
    }

    @Test func aRefusalArrivesBeforeTheConnectionCloses() async throws {
        let address = try await listener.start()
        defer { listener.stop() }
        let text = await listener.pairingLink(at: address)
        let link = try #require(PairingLink(text + "0"))
        var others: [String] = []
        for _ in 0..<200 {
            do {
                _ = try await pair(
                    with: link, deviceName: "Test", key: .makeSoftware(), connect: connect)
                others.append("paired")
            } catch ConnectError.refused(.pairingFailed) {
                continue
            } catch {
                others.append("\(error)")
            }
        }
        #expect(others == [])
    }

    @Test func aServerThatIsOffIsReported() async throws {
        let transport = try connect("127.0.0.1:1", String(repeating: "0", count: 64))
        await #expect {
            _ = try await transport.open()
        } throws: { error in
            if case TransportError.unreachable = error { true } else { false }
        }
    }
}

#endif

@Test @MainActor func theExampleServerWorksWithoutANetwork() async throws {
    let example = try await ExampleServer.make()
    let session = ServerSession(server: example.saved, connect: example.connect)
    session.start()
    defer { session.stop() }
    try await wait { session.status == .online }
    #expect(session.overview.openRequests.count == 2)
    let chat = try #require(session.overview.chatsByActivity.first)
    let projectId = try #require(chat.projectId)
    #expect(!session.overview.tasks(in: projectId).isEmpty)
    session.open(chat.id)
    try await wait { session.timeline(for: chat.id).timeline?.plan != nil }
}
