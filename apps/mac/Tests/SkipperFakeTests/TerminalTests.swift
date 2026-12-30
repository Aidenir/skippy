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
        try await Task.sleep(for: .milliseconds(5))
    }
    throw TimedOut()
}

/// Collects what a view would draw.
@MainActor
private final class Screen {
    var text = ""
    var resets = 0
    private(set) var attachment: TerminalAttachment?

    init(_ session: ServerSession, _ id: TerminalId) {
        attachment = session.attach(to: id) { [weak self] output in
            guard let self else { return }
            if output.reset {
                text = ""
                resets += 1
            }
            text += String(decoding: output.bytes, as: UTF8.self)
        }
    }

    func type(_ text: String) {
        attachment?.send(Data(text.utf8))
    }
}

@MainActor @Suite struct TerminalTests {
    private func session() async throws -> (ServerSession, FakeServer) {
        let example = try await ExampleServer.make(pace: .milliseconds(1))
        let session = ServerSession(server: example.saved, connect: example.connect)
        session.start()
        try await wait { session.status == .online }
        return (session, example.server)
    }

    private func open(in session: ServerSession) async throws -> TerminalId {
        let command = Command.openTerminal(
            OpenTerminal(place: .folder("/work/shop"), columns: 80, rows: 24))
        guard case .terminalOpened(let opened) = await session.perform(command) else {
            throw TimedOut()
        }
        try await wait { session.overview.terminals[opened.terminalId] != nil }
        return opened.terminalId
    }

    @Test func typingShowsUpAndTheSizeIsPassedOn() async throws {
        let (session, _) = try await session()
        defer { session.stop() }
        let id = try await open(in: session)
        let screen = Screen(session, id)
        // Nothing comes before the view knows its size.
        try await Task.sleep(for: .milliseconds(30))
        #expect(screen.text.isEmpty)

        for columns in 90...120 {
            screen.attachment?.resize(to: TerminalSize(columns: columns, rows: 30))
        }
        try await wait { screen.text.hasSuffix("$ ") }
        let last = TerminalSize(columns: 120, rows: 30)
        try await wait { session.overview.terminals[id]?.size == last }
        screen.type("ls\r")
        try await wait { screen.text.contains("ls: not run") }
        #expect(screen.resets == 1)
    }

    @Test func aLostConnectionGoesOnWhereItWas() async throws {
        let (session, server) = try await session()
        defer { session.stop() }
        let id = try await open(in: session)
        let screen = Screen(session, id)
        screen.attachment?.resize(to: .standard)
        screen.type("one\r")
        try await wait { screen.text.contains("one: not run") }

        await server.dropConnections()
        try await wait { session.status != .online }
        try await wait { session.status == .online }
        screen.type("two\r")
        try await wait { screen.text.contains("two: not run") }
        #expect(screen.resets == 1)
        // What was pieced together is what a fresh view gets.
        let fresh = Screen(session, id)
        fresh.attachment?.resize(to: .standard)
        try await wait { fresh.text == screen.text }
    }

    @Test func leavingTheShellEndsIt() async throws {
        let (session, _) = try await session()
        defer { session.stop() }
        let id = try await open(in: session)
        let screen = Screen(session, id)
        screen.attachment?.resize(to: .standard)
        screen.type("exit\r")
        try await wait { session.overview.terminals[id]?.endedWell == true }
        // Its last screen can still be read.
        let late = Screen(session, id)
        late.attachment?.resize(to: .standard)
        try await wait { late.text.contains("exit") }

        await session.perform(.closeTerminal(CloseTerminal(terminalId: id)))
        try await wait { session.overview.terminals[id] == nil }
    }

    @Test func aViewThatLeavesGetsNothingMore() async throws {
        let (session, _) = try await session()
        defer { session.stop() }
        let id = try await open(in: session)
        let left = Screen(session, id)
        let stays = Screen(session, id)
        for screen in [left, stays] { screen.attachment?.resize(to: .standard) }
        try await wait { !left.text.isEmpty && !stays.text.isEmpty }
        left.attachment?.detach()
        stays.type("ls\r")
        try await wait { stays.text.contains("not run") }
        #expect(!left.text.contains("ls"))
    }
}
