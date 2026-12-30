import Foundation
import SkipperProtocol

public struct TerminalSize: Sendable, Equatable {
    public let columns: UInt16
    public let rows: UInt16

    public init(columns: Int, rows: Int) {
        self.columns = UInt16(clamping: columns)
        self.rows = UInt16(clamping: rows)
    }

    /// For a terminal that no view has measured yet.
    public static let standard = TerminalSize(columns: 80, rows: 24)
}

/// Shows one terminal in one view, and goes on after the connection was lost.
///
/// Nothing is sent before the first `resize`, because the server draws the screen for the
/// size it knows.
@MainActor
public final class TerminalAttachment {
    public let terminalId: TerminalId
    fileprivate let show: (TerminalOutput) -> Void
    fileprivate var size: TerminalSize?
    fileprivate var isResizing = false
    /// Nil while there is no connection.
    fileprivate var channel: UInt32?
    /// How much output the view has.
    fileprivate var position: UInt64?
    fileprivate var hasEnded = false
    private weak var session: ServerSession?

    fileprivate init(
        _ terminalId: TerminalId, in session: ServerSession,
        show: @escaping (TerminalOutput) -> Void
    ) {
        self.terminalId = terminalId
        self.session = session
        self.show = show
    }

    /// Tells the server how much fits in the view.
    public func resize(to size: TerminalSize) {
        guard size != self.size else { return }
        self.size = size
        if channel == nil { session?.start(self) } else { session?.sendSize(of: self) }
    }

    /// Sends what the user typed. It is lost when there is no connection.
    public func send(_ bytes: Data) {
        session?.send(bytes, to: self)
    }

    /// Stops showing the terminal, which keeps running.
    public func detach() {
        session?.remove(self)
    }
}

/// The attachments of a session, and the channels they have on its connection.
@MainActor
struct TerminalChannels {
    fileprivate var attachments: [TerminalAttachment] = []
    private var last: UInt32 = 0

    fileprivate mutating func next() -> UInt32 {
        last &+= 1
        return last
    }

    fileprivate subscript(channel: UInt32) -> TerminalAttachment? {
        attachments.first { $0.channel == channel }
    }

    func disconnected() {
        for attachment in attachments { attachment.channel = nil }
    }
}

extension ServerSession {
    public func attach(
        to terminalId: TerminalId, show: @escaping (TerminalOutput) -> Void
    ) -> TerminalAttachment {
        let attachment = TerminalAttachment(terminalId, in: self, show: show)
        terminals.attachments.append(attachment)
        return attachment
    }

    /// Attaches every terminal on screen again.
    func startTerminals() {
        for attachment in terminals.attachments { start(attachment) }
    }

    func showTerminal(_ frame: Data) {
        guard case .output(let output)? = TerminalFrame(frame),
            let attachment = terminals[output.channel]
        else { return }
        attachment.position = output.position + UInt64(output.bytes.count)
        attachment.show(output)
    }

    func terminalDetached(_ detached: TerminalDetached) {
        guard let attachment = terminals[detached.channel] else { return }
        attachment.channel = nil
        attachment.hasEnded = true
    }

    fileprivate func start(_ attachment: TerminalAttachment) {
        guard status == .online, attachment.channel == nil, !attachment.hasEnded,
            attachment.size != nil
        else { return }
        // The size goes first, because a redraw is made for the size at that moment.
        sendSize(of: attachment)
        let channel = terminals.next()
        attachment.channel = channel
        send(
            .attachTerminal(
                AttachTerminal(
                    terminalId: attachment.terminalId, channel: channel,
                    after: attachment.position)))
    }

    /// Sends one size at a time, so that dragging the edge of a window does not flood the server.
    fileprivate func sendSize(of attachment: TerminalAttachment) {
        guard let size = attachment.size, !attachment.isResizing, !attachment.hasEnded,
            let terminal = overview.terminals[attachment.terminalId], terminal.state == .running,
            terminal.size != size
        else { return }
        attachment.isResizing = true
        let command = Command.resizeTerminal(
            ResizeTerminal(
                terminalId: attachment.terminalId, columns: size.columns, rows: size.rows))
        enqueue(CommandCall(id: UUID().uuidString, command: command)) {
            [weak self, weak attachment] outcome in
            guard let attachment else { return }
            attachment.isResizing = false
            if outcome == .done, attachment.size != size { self?.sendSize(of: attachment) }
        }
    }

    fileprivate func send(_ bytes: Data, to attachment: TerminalAttachment) {
        guard let channel = attachment.channel else { return }
        // Another device can have given the terminal its own size. The one in use decides.
        sendSize(of: attachment)
        send(.input(channel: channel, bytes: bytes))
    }

    fileprivate func remove(_ attachment: TerminalAttachment) {
        terminals.attachments.removeAll { $0 === attachment }
        if let channel = attachment.channel {
            attachment.channel = nil
            send(.detachTerminal(DetachTerminal(channel: channel)))
        }
    }
}

extension Terminal {
    public var size: TerminalSize { TerminalSize(columns: Int(columns), rows: Int(rows)) }

    /// The shell ended without an error, so there is nothing left to read.
    public var endedWell: Bool { state == .exited(TerminalExit(code: 0)) }

    public var name: String {
        if !title.isEmpty { return title }
        let last = folder.split(separator: "/").last.map(String.init)
        return last ?? "Terminal"
    }
}

extension Overview {
    /// Where a terminal beside this chat opens.
    public func terminalPlace(for chat: Chat) -> TerminalPlace {
        guard let project = project(of: chat) else { return .folder(chat.folder) }
        if project.chatId == chat.id { return .project(project.id) }
        let worktrees = self.worktrees.values.filter { worktree in
            guard worktree.taskId != nil, worktree.taskId == chat.taskId else { return false }
            return switch worktree.state {
            case .ready, .kept: true
            default: false
            }
        }
        // A task can work in several repositories. Its own folder holds all of them.
        guard worktrees.count == 1, let worktree = worktrees.first else {
            return .folder(chat.folder)
        }
        return .worktree(worktree.id)
    }

    /// The terminals that were opened beside this chat, or in the same place. Oldest first.
    public func terminals(beside chat: Chat) -> [Terminal] {
        terminals.values.filter { terminal in
            if chat.taskId != nil { return terminal.taskId == chat.taskId }
            if chat.projectId != nil {
                return terminal.projectId == chat.projectId && terminal.taskId == nil
            }
            return terminal.projectId == nil && terminal.folder == chat.folder
        }
        .sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
    }
}
