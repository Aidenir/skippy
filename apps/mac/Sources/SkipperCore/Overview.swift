import Foundation
import SkipperProtocol

/// What the app knows about a server, apart from what is said in the chats.
public struct Overview: Sendable, Equatable {
    public private(set) var chats: [ChatId: Chat] = [:]
    public private(set) var runningTurns: [TurnId: Turn] = [:]
    /// The newest turn in each chat that ended while the app was connected.
    public private(set) var lastEnded: [ChatId: Turn] = [:]
    public private(set) var openRequests: [RequestId: Request] = [:]

    public init() {}

    public mutating func replace(with snapshot: Snapshot) {
        chats = Dictionary(snapshot.chats.map { ($0.id, $0) }) { $1 }
        runningTurns = Dictionary(snapshot.runningTurns.map { ($0.id, $0) }) { $1 }
        openRequests = Dictionary(snapshot.openRequests.map { ($0.id, $0) }) { $1 }
        lastEnded = [:]
    }

    public mutating func update(_ chat: Chat) {
        chats[chat.id] = chat
    }

    public mutating func update(_ turn: Turn) {
        if turn.end == nil {
            runningTurns[turn.id] = turn
            lastEnded[turn.chatId] = nil
        } else {
            runningTurns[turn.id] = nil
            lastEnded[turn.chatId] = turn
        }
    }

    public mutating func update(_ request: Request) {
        openRequests[request.id] = request.state == .open ? request : nil
    }

    public func requests(in chatId: ChatId) -> [Request] {
        requestsByAge.filter { $0.chatId == chatId }
    }

    /// Oldest first.
    public var requestsByAge: [Request] {
        openRequests.values.sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
    }

    public func runningTurn(in chatId: ChatId) -> Turn? {
        runningTurns.values.first { $0.chatId == chatId }
    }

    /// Newest activity first, without archived chats.
    public var chatsByActivity: [Chat] {
        chats.values.filter { !$0.archived }
            .sorted { ($0.updatedAt, $0.id) > ($1.updatedAt, $1.id) }
    }
}

extension Chat {
    private static let quietAfter: TimeInterval = 7 * 24 * 60 * 60

    /// Quiet chats leave the sidebar after a week, and return when they need attention.
    public func isActive(now: Date) -> Bool {
        status != .idle || now.timeIntervalSince(updatedAt.date) < Self.quietAfter
    }
}

extension Timestamp {
    public var date: Date { Date(timeIntervalSince1970: Double(self) / 1000) }

    public init(_ date: Date) {
        self = UInt64(max(0, date.timeIntervalSince1970 * 1000))
    }
}
