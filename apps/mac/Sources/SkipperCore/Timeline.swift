import Foundation
import SkipperProtocol

/// The loaded part of a chat: its newest items, in order.
public struct Timeline: Sendable, Equatable {
    public private(set) var items: [Item]
    public private(set) var turns: [TurnId: Turn]
    public private(set) var requests: [RequestId: Request]
    /// There are older items on the server.
    public private(set) var hasMore: Bool
    /// The server started over, so these items may have changed. A new page replaces them.
    public var isStale = false

    public init(_ page: ChatItems) {
        items = page.items.sorted { $0.position < $1.position }
        turns = Dictionary(page.turns.map { ($0.id, $0) }) { $1 }
        requests = Dictionary(page.requests.map { ($0.id, $0) }) { $1 }
        hasMore = page.hasMore
    }

    public mutating func addOlder(_ page: ChatItems) {
        let known = Set(items.map(\.id))
        items = (page.items.filter { !known.contains($0.id) } + items)
            .sorted { $0.position < $1.position }
        for turn in page.turns { turns[turn.id] = turn }
        for request in page.requests { requests[request.id] = request }
        hasMore = page.hasMore
    }

    public mutating func update(_ turn: Turn) {
        turns[turn.id] = turn
    }

    public mutating func update(_ request: Request) {
        requests[request.id] = request
    }

    public mutating func update(_ item: Item) {
        if let index = items.lastIndex(where: { $0.id == item.id }) {
            if items[index].position == item.position {
                items[index] = item
                return
            }
            items.remove(at: index)
        } else if hasMore, let oldest = items.first, item.position < oldest.position {
            // It belongs to a part that is not loaded, and comes along when that part is.
            return
        }
        let index = items.lastIndex { $0.position <= item.position }.map { $0 + 1 } ?? 0
        items.insert(item, at: index)
    }

    public mutating func remove(_ itemId: ItemId) {
        items.removeAll { $0.id == itemId }
    }

    public mutating func append(_ change: TextAppended) {
        guard let index = items.lastIndex(where: { $0.id == change.itemId }) else { return }
        items[index] = items[index].appending(change.text)
    }
}

extension Item {
    func appending(_ text: String) -> Item {
        let newContent: ItemContent
        switch content {
        case .agentMessage(let message):
            newContent = .agentMessage(message.appending(text))
        case .thought(let thought):
            newContent = .thought(thought.appending(text))
        case .shell(let shell):
            newContent = .shell(
                BackgroundShell(
                    command: shell.command, status: shell.status, output: shell.output + text,
                    exitCode: shell.exitCode))
        default:
            return self
        }
        return with(content: newContent)
    }

    public func with(content: ItemContent) -> Item {
        Item(
            id: id, chatId: chatId, turnId: turnId, parentId: parentId, position: position,
            createdAt: createdAt, content: content)
    }
}

extension AgentText {
    fileprivate func appending(_ more: String) -> AgentText {
        AgentText(text: text + more, attachments: attachments, complete: complete)
    }
}

/// One line or block in the chat as the user sees it.
public enum TimelineRow: Equatable, Identifiable, Sendable {
    case userMessage(Item, UserMessage)
    case agentMessage(Item, AgentText)
    /// Tool calls and thoughts in a row, folded into one line.
    case activity([Item])
    case subagent(Item, Subagent, [TimelineRow])
    /// What a subagent did, when the item that started it is not loaded.
    case earlierSubagent(ItemId, [TimelineRow])
    case shell(Item, BackgroundShell)
    case notice(Item, Notice)
    /// The user's lasting answer, given or taken back.
    case standingAnswer(Item, StandingAnswerNote)
    case answered(Request, Answer)
    /// A turn that stopped before it was done.
    case stopped(Turn, TurnEnd)

    public var id: String {
        switch self {
        case .userMessage(let item, _), .agentMessage(let item, _), .subagent(let item, _, _),
            .shell(let item, _), .notice(let item, _), .standingAnswer(let item, _):
            item.id
        case .activity(let items): items[0].id
        case .earlierSubagent(let id, _): id
        case .answered(let request, _): request.id
        case .stopped(let turn, _): turn.id
        }
    }
}

extension Timeline {
    /// The items as rows. Plans are left out, because they show beside the chat.
    public var rows: [TimelineRow] {
        let children = Dictionary(grouping: items, by: \.parentId)
        let loaded = Set(items.map(\.id))
        var seen: Set<ItemId> = []
        let missingParents = items.compactMap(\.parentId).filter {
            !loaded.contains($0) && seen.insert($0).inserted
        }
        // They started before everything that is loaded, so they come first.
        return missingParents.map { parent in
            .earlierSubagent(
                parent, Self.rows(under: parent, in: children, followedBy: [:], depth: 1))
        } + Self.rows(under: nil, in: children, followedBy: extraRows, depth: 0)
    }

    /// Answers and early ends have no position of their own, so each follows an item.
    private var extraRows: [ItemId: [TimelineRow]] {
        let main = items.filter { $0.parentId == nil }
        var extra: [ItemId: [TimelineRow]] = [:]
        for request in requests.values.sorted(by: { $0.createdAt < $1.createdAt }) {
            guard case .answered(let answer) = request.state else { continue }
            let before = main.last {
                (request.turnId == nil || $0.turnId == request.turnId)
                    && $0.createdAt <= request.createdAt
            }
            if let before { extra[before.id, default: []].append(.answered(request, answer)) }
        }
        for turn in turns.values {
            guard let end = turn.end, end.reason != .finished || end.message != nil,
                let last = main.last(where: { $0.turnId == turn.id })
            else { continue }
            extra[last.id, default: []].append(.stopped(turn, end))
        }
        return extra
    }

    private static func rows(
        under parent: ItemId?, in children: [ItemId?: [Item]],
        followedBy extra: [ItemId: [TimelineRow]], depth: Int
    ) -> [TimelineRow] {
        // Agents do not nest this deep. The limit only stops items that point at each other.
        guard depth < 16 else { return [] }
        var rows: [TimelineRow] = []
        var activity: [Item] = []
        func closeActivity() {
            if !activity.isEmpty { rows.append(.activity(activity)) }
            activity = []
        }
        for item in children[parent] ?? [] {
            defer {
                if let following = extra[item.id] {
                    closeActivity()
                    rows += following
                }
            }
            let row: TimelineRow
            switch item.content {
            case .toolCall, .thought, .other:
                activity.append(item)
                continue
            case .plan:
                continue
            case .agentMessage(let message):
                if message.text.isEmpty && message.attachments.isEmpty { continue }
                row = .agentMessage(item, message)
            case .userMessage(let message): row = .userMessage(item, message)
            case .shell(let shell): row = .shell(item, shell)
            case .notice(let notice): row = .notice(item, notice)
            case .agentSwitch(let change):
                let text = "\(change.to) took over from \(change.from)."
                row = .notice(item, Notice(level: .info, text: text))
            case .standingAnswer(let note): row = .standingAnswer(item, note)
            case .subagent(let subagent):
                row = .subagent(
                    item, subagent, Self.rows(under: item.id, in: children, followedBy: [:], depth: depth + 1))
            }
            closeActivity()
            rows.append(row)
        }
        closeActivity()
        return rows
    }

    /// The subagents that an item is inside of, from the inside out. The last one may not be
    /// loaded.
    public func parents(of itemId: ItemId) -> [ItemId] {
        var parents: [ItemId] = []
        var current = itemId
        while let parent = items.first(where: { $0.id == current })?.parentId,
            !parents.contains(parent)
        {
            parents.append(parent)
            current = parent
        }
        return parents
    }

    /// The main agent's current to-do list.
    public var plan: Plan? {
        for item in items.reversed() where item.parentId == nil {
            if case .plan(let plan) = item.content { return plan }
        }
        return nil
    }

    /// Subagents and shells that are running now.
    public var running: [Item] {
        items.filter { item in
            switch item.content {
            case .subagent(let subagent): subagent.status == .running
            case .shell(let shell): shell.status == .running
            default: false
            }
        }
    }
}

/// Sums up what an agent did, such as "Read 3 files, ran 1 command".
public func summary(of activity: [Item]) -> String {
    var counts: [ToolKind: Int] = [:]
    var order: [ToolKind] = []
    var others = 0
    for item in activity {
        switch item.content {
        case .toolCall(let call):
            // A running call is what the user wants to know about.
            if call.status == .running { return call.title }
            if counts[call.kind] == nil { order.append(call.kind) }
            counts[call.kind, default: 0] += 1
        case .other: others += 1
        default: break
        }
    }
    if order.isEmpty { return others > 0 ? "Other output" : "Thought about it" }
    let parts = order.map { phrase(for: $0, count: counts[$0] ?? 0) }
    let text = parts.joined(separator: ", ")
    return text.prefix(1).uppercased() + text.dropFirst()
}

private func phrase(for kind: ToolKind, count: Int) -> String {
    func counted(_ verb: String, _ noun: String) -> String {
        "\(verb) \(count) \(noun)\(count == 1 ? "" : "s")"
    }
    return switch kind {
    case .read: counted("read", "file")
    case .edit: counted("edited", "file")
    case .delete: counted("deleted", "file")
    case .move: counted("moved", "file")
    case .search: counted("searched", "time")
    case .execute: counted("ran", "command")
    case .think: "thought"
    case .fetch: counted("opened", "page")
    case .switchMode: "changed mode"
    case .other: counted("used", "tool")
    }
}
