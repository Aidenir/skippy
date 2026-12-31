import SkipperProtocol
import Testing

@testable import SkipperCore

private func item(
    _ id: ItemId, at position: UInt64, under parent: ItemId? = nil, _ content: ItemContent
) -> Item {
    Item(
        id: id, chatId: "chat", turnId: nil, parentId: parent, position: position, createdAt: 0,
        content: content)
}

private func said(_ text: String, _ delivery: Delivery = .delivered) -> ItemContent {
    .userMessage(UserMessage(text: text, attachments: [], sender: .user, delivery: delivery))
}

private func wrote(_ text: String, complete: Bool = true) -> ItemContent {
    .agentMessage(AgentText(text: text, attachments: [], complete: complete))
}

private func tool(_ kind: ToolKind, _ status: ToolStatus = .succeeded) -> ItemContent {
    .toolCall(
        ToolCall(
            name: nil, title: "Title", kind: kind, status: status, content: [], locations: [],
            inputJson: nil, outputJson: nil))
}

private func timeline(_ items: [Item], hasMore: Bool = false) -> Timeline {
    Timeline(
        ChatItems(chatId: "chat", items: items, turns: [], requests: [], hasMore: hasMore))
}

@Test func deliveredMessageMovesDown() {
    var chat = timeline([
        item("question", at: 1, said("Later", .waiting)), item("answer", at: 2, wrote("Hi")),
    ])
    chat.update(item("question", at: 3, said("Later")))
    #expect(chat.items.map(\.id) == ["answer", "question"])
    #expect(chat.items.last?.content == said("Later"))
}

@Test func changesToUnloadedItemsWait() {
    var chat = timeline([item("b", at: 5, wrote("b"))], hasMore: true)
    chat.update(item("a", at: 2, wrote("a")))
    #expect(chat.items.map(\.id) == ["b"])

    chat.addOlder(
        ChatItems(
            chatId: "chat", items: [item("a", at: 2, wrote("a")), item("b", at: 5, wrote("old"))],
            turns: [], requests: [], hasMore: false))
    #expect(chat.items.map(\.id) == ["a", "b"])
    #expect(chat.items.last?.content == wrote("b"))
    #expect(!chat.hasMore)
}

@Test func textIsAppendedToKnownItemsOnly() {
    let shell = BackgroundShell(command: "run", status: .running, output: "1\n", exitCode: nil)
    var chat = timeline([
        item("text", at: 1, wrote("Hel", complete: false)), item("shell", at: 2, .shell(shell)),
    ])
    chat.append(TextAppended(chatId: "chat", itemId: "text", text: "lo"))
    chat.append(TextAppended(chatId: "chat", itemId: "shell", text: "2\n"))
    chat.append(TextAppended(chatId: "chat", itemId: "unknown", text: "?"))
    #expect(chat.items.count == 2)
    #expect(chat.items[0].content == wrote("Hello", complete: false))
    guard case .shell(let updated) = chat.items[1].content else {
        Issue.record("The shell is gone")
        return
    }
    #expect(updated.output == "1\n2\n")
}

@Test func workIsFoldedAndSubagentsNest() {
    let subagent = Subagent(title: "Search", status: .succeeded)
    let chat = timeline([
        item("1", at: 1, said("Go")),
        item("2", at: 2, tool(.read)),
        item("3", at: 3, tool(.read)),
        item("4", at: 4, wrote("Found it")),
        item("5", at: 5, .subagent(subagent)),
        item("6", at: 6, under: "5", tool(.search)),
        item("7", at: 7, .plan(Plan(entries: []))),
        item("8", at: 8, tool(.execute)),
    ])
    #expect(chat.rows.map(\.id) == ["1", "2", "4", "5", "8"])
    #expect(chat.rows[1] == .activity([chat.items[1], chat.items[2]]))
    #expect(chat.rows[3] == .subagent(chat.items[4], subagent, [.activity([chat.items[5]])]))
    #expect(chat.plan == Plan(entries: []))
}

@Test func activityIsSummedUp() {
    let done = [
        item("1", at: 1, tool(.read)), item("2", at: 2, tool(.execute)),
        item("3", at: 3, tool(.read)),
    ]
    #expect(summary(of: done) == "Read 2 files, ran 1 command")
    #expect(summary(of: done + [item("4", at: 4, tool(.edit, .running))]) == "Title")
}

@Test func answersAndEarlyEndsStayInTheChat() {
    func worked(_ id: ItemId, at position: UInt64, _ content: ItemContent) -> Item {
        Item(
            id: id, chatId: "chat", turnId: "turn", parentId: nil, position: position,
            createdAt: position * 10, content: content)
    }
    var chat = timeline([
        worked("1", at: 1, said("Go")), worked("2", at: 2, tool(.read)),
        worked("3", at: 3, tool(.read)),
    ])
    let answer = Answer.permission(PermissionAnswer(optionId: "yes", note: nil))
    let request = { (state: RequestState) in
        Request(
            id: "request", chatId: "chat", turnId: "turn", subagentId: nil, toolCallId: nil,
            createdAt: 25, content: .permission(Permission(title: "Sure?", options: [])),
            state: state)
    }
    chat.update(request(.open))
    #expect(chat.rows.map(\.id) == ["1", "2"])
    chat.update(request(.answered(answer)))
    #expect(chat.rows.map(\.id) == ["1", "2", "request", "3"])

    let end = TurnEnd(reason: .failed, at: 40, message: nil)
    let turn = Turn(
        id: "turn", chatId: "chat", agentId: "fake", startedBy: .message, startedAt: 0, end: end)
    chat.update(turn)
    #expect(chat.rows.last == .stopped(turn, end))
}

@Test func aSubagentShowsWithoutTheItemThatStartedIt() {
    let chat = timeline(
        [
            item("5", at: 5, under: "1", tool(.search)), item("6", at: 6, wrote("Hi")),
            item("7", at: 7, under: "1", wrote("Found it")),
        ], hasMore: true)
    #expect(chat.rows.map(\.id) == ["1", "6"])
    guard case .earlierSubagent(_, let inner) = chat.rows.first else {
        Issue.record("The subagent is missing")
        return
    }
    #expect(inner.map(\.id) == ["5", "7"])
}

@Test func theSubagentsAroundAMessageAreFound() {
    let subagent = { (title: String) in
        ItemContent.subagent(Subagent(title: title, status: .succeeded))
    }
    let chat = timeline(
        [
            item("5", at: 5, under: "1", subagent("Inner")),
            item("6", at: 6, under: "5", wrote("Found it")),
            item("7", at: 7, wrote("Hi")),
        ], hasMore: true)
    // The folds that have to be open for it to show, also when the outer one is not loaded.
    #expect(chat.parents(of: "6") == ["5", "1"])
    guard case .earlierSubagent("1", let outer) = chat.rows.first,
        case .subagent(let item, _, let inner) = outer.first
    else {
        Issue.record("The subagents are missing")
        return
    }
    #expect(item.id == "5")
    #expect(inner.map(\.id) == ["6"])
    #expect(chat.parents(of: "7").isEmpty)
    #expect(chat.parents(of: "unknown").isEmpty)
}

@Test func workForATaskHasItsOwnRow() {
    func call(
        _ name: String, _ status: ToolStatus = .succeeded, output: String = "",
        input: String? = nil
    ) -> ItemContent {
        .toolCall(
            ToolCall(
                name: name, title: name, kind: .other, status: status,
                content: [.text(TextBlock(text: output))], locations: [], inputJson: input,
                outputJson: nil))
    }
    let input = #"{"task":"b","text":"Make it blue"}"#
    let chat = timeline([
        item("1", at: 1, tool(.read)),
        item("2", at: 2, call("mcp__skipper__create_task", output: "Created task a-1. It waits.")),
        item("3", at: 3, call("skipper/message_task", input: input)),
        item("4", at: 4, call("skipper/create_task", .failed, output: "Created task c.")),
        item("5", at: 5, call("mcp__skipper__message_task", .running, input: input)),
        item("6", at: 6, call("mcp__other__create_task", output: "Created task d.")),
    ])
    #expect(chat.rows.map(\.id) == ["1", "2", "3", "4"])
    let work = chat.rows.compactMap { row -> HandedOut? in
        if case .handedOut(_, let work) = row { work } else { nil }
    }
    #expect(
        work == [
            HandedOut(kind: .created, taskId: "a-1", text: nil),
            HandedOut(kind: .passedOn, taskId: "b", text: "Make it blue"),
        ])
}

@Test func aPassedOnMessageSaysWhereItIsFrom() {
    func message(_ text: String, from sender: Sender) -> UserMessage {
        UserMessage(text: text, attachments: [], sender: sender, delivery: .delivered)
    }
    let text = "From the project's chat:\n\nMake it blue"
    #expect(message(text, from: .skipper).passedOnText == "Make it blue")
    #expect(message(text, from: .user).passedOnText == nil)
    #expect(message("The checks failed.", from: .skipper).passedOnText == nil)
}
