import Foundation
import SkipperCore
import SkipperProtocol

/// A shell that only pretends. It shows what is typed, and runs nothing.
struct FakeTerminal {
    var terminal: Terminal
    var output = Data()
    private var line = ""

    init(_ terminal: Terminal) {
        self.terminal = terminal
        output = Data(
            "This is the example server, so commands do not run. Type “exit” to leave.\r\n".utf8)
        output += Self.prompt
    }

    private static let prompt = Data("\u{1b}[32mexample\u{1b}[0m $ ".utf8)

    /// Returns what the shell writes back, and whether it ended.
    mutating func type(_ input: Data) -> (output: Data, ended: Bool) {
        var written = Data()
        var ended = false
        for character in String(decoding: input, as: UTF8.self) where !ended {
            switch character {
            case "\r", "\n", "\r\n":
                written += Data("\r\n".utf8)
                ended = line.trimmingCharacters(in: .whitespaces) == "exit"
                if !ended {
                    if !line.isEmpty { written += Data("\(line): not run\r\n".utf8) }
                    written += Self.prompt
                }
                line = ""
            case "\u{7f}":
                if line.popLast() != nil { written += Data("\u{8} \u{8}".utf8) }
            case let character where character.unicodeScalars.allSatisfy { $0.value >= 32 }:
                line.append(character)
                written += Data(String(character).utf8)
            default: break
            }
        }
        output += written
        return (written, ended)
    }
}

extension FakeServer {
    private static let noTerminal = Failure(
        reason: .notFound, message: "That terminal does not exist.")

    @discardableResult
    func addTerminal(at place: TerminalPlace, columns: UInt16 = 80, rows: UInt16 = 24)
        -> TerminalId?
    {
        let projectId: ProjectId?
        let folder: String
        switch place {
        case .folder(let path):
            projectId = nil
            folder = path
        case .project(let id):
            guard let chat = projects[id].flatMap({ chats[$0.chatId] }) else { return nil }
            projectId = id
            folder = chat.folder
        case .worktree: return nil
        }
        // The folder of a task's chat belongs to that task.
        let chat = chats.values.first { $0.projectId != nil && $0.folder == folder }
        let terminal = Terminal(
            id: UUID().uuidString, projectId: projectId ?? chat?.projectId,
            taskId: projectId == nil ? chat?.taskId : nil, title: "zsh", folder: folder,
            columns: columns, rows: rows, state: .running, createdAt: now)
        terminals[terminal.id] = FakeTerminal(terminal)
        publish(.terminal(terminal))
        return terminal.id
    }

    func openTerminal(_ open: OpenTerminal) -> CommandOutcome {
        guard let id = addTerminal(at: open.place, columns: open.columns, rows: open.rows)
        else {
            return .failed(Failure(reason: .notFound, message: "That folder does not exist."))
        }
        return .terminalOpened(TerminalOpened(terminalId: id))
    }

    func resizeTerminal(_ resize: ResizeTerminal) -> CommandOutcome {
        guard let terminal = terminals[resize.terminalId]?.terminal else {
            return .failed(Self.noTerminal)
        }
        set(terminal.with(columns: resize.columns, rows: resize.rows))
        return .done
    }

    func closeTerminal(_ close: CloseTerminal) -> CommandOutcome {
        guard let terminal = terminals[close.terminalId]?.terminal else {
            return .failed(Self.noTerminal)
        }
        set(terminal.with(state: .closed))
        detachAll(from: terminal.id)
        terminals[terminal.id] = nil
        return .done
    }

    func attach(_ attach: AttachTerminal, on id: ConnectionId) {
        guard let connection = connections[id] else { return }
        func refuse(_ reason: DetachReason) {
            connection.send(
                .terminalDetached(TerminalDetached(channel: attach.channel, reason: reason)))
        }
        guard let terminal = terminals[attach.terminalId] else { return refuse(.notFound) }
        guard connection.channels[attach.channel] == nil else { return refuse(.unsupported) }
        let all = terminal.output
        let after = attach.after.flatMap { $0 <= UInt64(all.count) ? Int($0) : nil }
        connection.sendFrame(
            .output(
                TerminalOutput(
                    channel: attach.channel, position: UInt64(after ?? 0), reset: after == nil,
                    bytes: Data(all.dropFirst(after ?? 0)))))
        guard terminal.terminal.state == .running else { return refuse(.ended) }
        connections[id]?.channels[attach.channel] = attach.terminalId
    }

    func detach(_ detach: DetachTerminal, on id: ConnectionId) {
        guard connections[id]?.channels.removeValue(forKey: detach.channel) != nil else { return }
        connections[id]?.send(
            .terminalDetached(TerminalDetached(channel: detach.channel, reason: .requested)))
    }

    func receive(_ frame: TerminalFrame, from id: ConnectionId) {
        guard case .input(let channel, let bytes) = frame,
            let terminalId = connections[id]?.channels[channel],
            let before = terminals[terminalId]?.output.count,
            let (output, ended) = terminals[terminalId]?.type(bytes)
        else { return }
        for connection in connections.values {
            for (channel, attached) in connection.channels where attached == terminalId {
                connection.sendFrame(
                    .output(
                        TerminalOutput(
                            channel: channel, position: UInt64(before), reset: false,
                            bytes: output)))
            }
        }
        if ended, let terminal = terminals[terminalId]?.terminal {
            set(terminal.with(state: .exited(TerminalExit(code: 0))))
            detachAll(from: terminalId)
        }
    }

    private func detachAll(from terminalId: TerminalId) {
        for (id, connection) in connections {
            for (channel, attached) in connection.channels where attached == terminalId {
                connection.send(
                    .terminalDetached(TerminalDetached(channel: channel, reason: .ended)))
                connections[id]?.channels[channel] = nil
            }
        }
    }

    private func set(_ terminal: Terminal) {
        terminals[terminal.id]?.terminal = terminal
        publish(.terminal(terminal))
    }
}

extension Terminal {
    fileprivate func with(
        columns: UInt16? = nil, rows: UInt16? = nil, state: TerminalState? = nil
    ) -> Terminal {
        Terminal(
            id: id, projectId: projectId, taskId: taskId, title: title, folder: folder,
            columns: columns ?? self.columns, rows: rows ?? self.rows,
            state: state ?? self.state, createdAt: createdAt)
    }
}
