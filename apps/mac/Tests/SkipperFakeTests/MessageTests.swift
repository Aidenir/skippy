import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

@MainActor
private func wait(until condition: () -> Bool) async throws {
    for _ in 0..<1000 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(10))
    }
    Issue.record("Waited too long")
}

@MainActor
private func connect() async throws -> (ExampleServer, ServerSession) {
    let example = try await ExampleServer.make(pace: .milliseconds(1))
    let session = ServerSession(server: example.saved, connect: example.connect)
    session.start()
    try await wait { session.status == .online }
    return (example, session)
}

@Test @MainActor func aFileGoesAlongWithAMessage() async throws {
    let (_, session) = try await connect()
    defer { session.stop() }
    // More than one part.
    let data = Data((0..<1_500_000).map { UInt8(truncatingIfNeeded: $0) })
    let file = DraftAttachment(name: "numbers.bin", mimeType: "application/octet-stream", data: data)
    #expect(await session.upload(data, as: file.attachment) == nil)
    #expect(await session.download(file.attachment) == data)

    let create = CreateChat(
        agentId: "claude", folder: nil, title: nil, projectId: nil, taskId: nil, settings: nil)
    guard case .chatCreated(let created) = await session.perform(.createChat(create)) else {
        Issue.record("The chat was not created")
        return
    }
    session.open(created.chatId)
    session.sendMessage("Look", attachments: [file.attachment], to: created.chatId)
    try await wait {
        session.timeline(for: created.chatId).timeline?.items.contains { item in
            if case .userMessage(let message) = item.content {
                message.attachments == [file.attachment]
            } else {
                false
            }
        } ?? false
    }
    // The message can be in the chat just before the server says that it was saved.
    try await wait { session.outgoing.isEmpty }
}

@Test @MainActor func aWaitingMessageCanBeChangedAndRemoved() async throws {
    let (_, session) = try await connect()
    defer { session.stop() }
    // Its agent waits for an answer, so new messages wait too.
    let chat = try #require(
        session.overview.quickChats.first { !session.overview.requests(in: $0.id).isEmpty })
    session.open(chat.id)
    session.sendMessage("First", to: chat.id)
    func waiting() -> (Item, UserMessage)? {
        for item in session.timeline(for: chat.id).timeline?.items ?? [] {
            if case .userMessage(let message) = item.content, message.delivery == .waiting {
                return (item, message)
            }
        }
        return nil
    }
    try await wait { waiting() != nil }
    let (item, _) = try #require(waiting())
    await session.perform(
        .editMessage(EditMessage(itemId: item.id, text: "Second", attachments: [])))
    try await wait { waiting()?.1.text == "Second" }
    await session.perform(.removeMessage(RemoveMessage(itemId: item.id)))
    try await wait { waiting() == nil }
}

@Test @MainActor func whatWasAllowedCanBeTakenBack() async throws {
    let (_, session) = try await connect()
    defer { session.stop() }
    let project = try #require(session.overview.projects.values.first { $0.title == "Gift cards" })
    let answer = try #require(session.overview.standingAnswers(in: project.id).first)
    #expect(answer.summary == "Merge ready pull requests without asking")
    #expect(session.overview.name(of: answer.place) == "in “Gift cards”")
    #expect(session.overview.otherStandingAnswers.isEmpty)
    await session.perform(
        .removeStandingAnswer(RemoveStandingAnswer(standingAnswerId: answer.id)))
    try await wait { session.overview.standingAnswers(in: project.id).isEmpty }
}

@Test @MainActor func anotherAgentTakesOverAChat() async throws {
    let (_, session) = try await connect()
    defer { session.stop() }
    // Its agent waits for an answer, so the switch waits too.
    let id = try #require(
        session.overview.quickChats.first { !session.overview.requests(in: $0.id).isEmpty }).id
    let first = try #require(session.overview.chats[id]).agentId
    let other = try #require(session.agents.first { $0.id != first }).id
    session.open(id)
    try await wait { session.timeline(for: id).timeline != nil }
    func choose(_ agentId: AgentId, interrupt: Bool) async {
        let change = SwitchAgent(chatId: id, agentId: agentId, interrupt: interrupt)
        #expect(await session.perform(.switchAgent(change)) == .done)
    }
    await choose(other, interrupt: false)
    try await wait { session.overview.chats[id]?.nextAgentId == other }
    #expect(session.overview.chats[id]?.agentId == first)
    await choose(first, interrupt: false)
    try await wait { session.overview.chats[id]?.nextAgentId == nil }
    #expect(session.overview.chats[id]?.agentId == first)

    await choose(other, interrupt: true)
    try await wait { session.overview.chats[id]?.agentId == other }
    #expect(session.overview.chats[id]?.nextAgentId == nil)
    try await wait {
        session.timeline(for: id).timeline?.rows.contains { row in
            if case .agentSwitch(_, let change) = row {
                change.from == first && change.to == other
            } else {
                false
            }
        } ?? false
    }
}

@Test @MainActor func aFinishedChatIsNews() async throws {
    let (_, session) = try await connect()
    defer { session.stop() }
    var news: [News] = []
    session.onNews = { news.append($0) }
    let create = CreateChat(
        agentId: "claude", folder: nil, title: "Counting", projectId: nil, taskId: nil,
        settings: nil)
    guard case .chatCreated(let created) = await session.perform(.createChat(create)) else {
        Issue.record("The chat was not created")
        return
    }
    session.sendMessage("Count to three", to: created.chatId)
    try await wait { news.contains { $0.place == .chat(created.chatId) } }
    let mine = news.filter { $0.place == .chat(created.chatId) }
    #expect(mine.map(\.kind) == [.finished])
    #expect(mine.first?.title == "Counting")
}
