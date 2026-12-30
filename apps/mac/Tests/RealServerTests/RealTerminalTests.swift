import Foundation
import SkipperCore
import SkipperProtocol
import SwiftTerm
import Testing

/// What the app would show, drawn by the same emulator as in its window.
@MainActor
private final class Screen {
    private final class Silent: TerminalDelegate {
        func send(source: SwiftTerm.Terminal, data: ArraySlice<UInt8>) {}
    }

    private let silent = Silent()
    private let terminal: SwiftTerm.Terminal
    private var attachment: TerminalAttachment?

    init(_ session: ServerSession, _ id: TerminalId, columns: Int, rows: Int) {
        terminal = SwiftTerm.Terminal(
            delegate: silent, options: TerminalOptions(cols: columns, rows: rows))
        attachment = session.attach(to: id) { [weak self] output in
            if output.reset { self?.terminal.resetToInitialState() }
            self?.terminal.feed(byteArray: [UInt8](output.bytes))
        }
        attachment?.resize(to: TerminalSize(columns: columns, rows: rows))
    }

    func resize(columns: Int, rows: Int) {
        terminal.resize(cols: columns, rows: rows)
        attachment?.resize(to: TerminalSize(columns: columns, rows: rows))
    }

    func type(_ text: String) {
        attachment?.send(Data(text.utf8))
    }

    var rows: [String] {
        (0..<terminal.rows).map { row in
            let line = (0..<terminal.cols).map { column in
                let character = terminal.getCharacter(col: column, row: row) ?? " "
                return character == "\0" ? " " : character
            }
            return String(line).trimmingCharacters(in: .whitespaces)
        }
    }
}

@MainActor @Suite(.enabled(if: program != nil)) struct RealTerminalTests {
    @Test func vimSurvivesTheServerAndResizes() async throws {
        let folder = FileManager.default.temporaryDirectory
            .appending(path: "skipper-vim-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let lines = (1...100).map { "line \($0)" }.joined(separator: "\n") + "\n"
        try Data(lines.utf8).write(to: folder.appending(path: "lines.txt"))

        let connect: TransportFactory = { try WebSocketTransport(address: $0, fingerprint: $1) }
        let server = RealServer(program: try #require(program))
        try server.start()
        let saved = try await pair(
            with: server.pairingLink(), deviceName: "Test", key: .makeSoftware(), connect: connect)
        let session = ServerSession(server: saved, connect: connect)
        session.start()
        defer { session.stop() }
        try await wait(for: "the connection") { session.status == .online }

        let open = OpenTerminal(place: .folder(folder.path), columns: 80, rows: 24)
        guard case .terminalOpened(let opened) = await session.perform(.openTerminal(open)) else {
            throw ServerError(description: "The terminal did not open")
        }
        let id = opened.terminalId
        try await wait(for: "the terminal") { session.overview.terminals[id] != nil }
        let screen = Screen(session, id, columns: 80, rows: 24)
        try await wait(for: "the prompt") { screen.rows.contains { !$0.isEmpty } }
        // Typed after leaving vim, "exit" can end up in vim, which has not quit yet.
        screen.type("vim -u NONE lines.txt; exit\r")
        try await wait(for: "vim") { screen.rows.first == "line 1" }

        server.kill()
        try await wait(for: "the app to notice") { session.status != .online }
        try server.start()
        try await wait(for: "the connection to return") { session.status == .online }
        screen.type("G")
        try await wait(for: "the end of the file") { screen.rows[22] == "line 100" }

        // A window that opens now sees the same.
        let fresh = Screen(session, id, columns: 80, rows: 24)
        try await wait(for: "a fresh view") { fresh.rows == screen.rows }

        screen.resize(columns: 100, rows: 40)
        screen.type("gg")
        try await wait(for: "vim to use the new size") {
            screen.rows[0] == "line 1" && screen.rows[38] == "line 39"
        }

        screen.type(":q!\r")
        try await wait(for: "the shell to end") {
            if case .exited = session.overview.terminals[id]?.state { true } else { false }
        }
        await session.perform(.closeTerminal(CloseTerminal(terminalId: id)))
        try await wait(for: "the terminal to go") { session.overview.terminals[id] == nil }
    }
}
