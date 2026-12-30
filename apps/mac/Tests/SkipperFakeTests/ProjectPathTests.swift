import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

private struct Failed: Error, CustomStringConvertible {
    let description: String
}

@MainActor
private func wait(for what: String, until condition: () -> Bool) async throws {
    for _ in 0..<1000 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(10))
    }
    throw Failed(description: "Waited too long for \(what)")
}

/// From choosing a ticket to merging the pull requests, the way the app does it.
@Test @MainActor func aTicketBecomesMergedPullRequests() async throws {
    let example = try await ExampleServer.make(pace: .milliseconds(1))
    let session = ServerSession(server: example.saved, connect: example.connect)
    session.start()
    defer { session.stop() }
    try await wait(for: "the connection") { session.status == .online }

    let found = try await session.findTickets("SHOP-60").get()
    let ticket = try #require(found.first)
    let create = CreateProject(
        title: nil, agentId: "claude", ticketId: ticket.id, repositoryFolders: ["/work/new"])
    guard case .projectCreated(let created) = await session.perform(.createProject(create)) else {
        throw Failed(description: "The project was not created")
    }
    session.sendMessage("Start on \(ticket.key).", to: created.chatId)
    try await wait(for: "the trust question") {
        session.overview.chats[created.chatId]?.status == .needsYou
    }
    let project = try #require(session.overview.projects[created.projectId])
    #expect(project.title == ticket.title)
    let repository = try #require(session.overview.repositories(of: project).first)
    #expect(session.overview.needsYou.contains(.trust(repository)))
    #expect(session.overview.runningTurn(in: created.chatId) == nil)

    await session.perform(
        .trustRepository(TrustRepository(repositoryId: repository.id, trusted: true)))
    try await wait(for: "the project's agent") {
        session.overview.chats[created.chatId]?.status == .idle
    }

    let tasks = session.overview.tasks(in: project.id)
    #expect(tasks.count == 2)
    #expect(tasks.allSatisfy { $0.ticketId.flatMap { session.overview.tickets[$0] } != nil })
    for task in tasks {
        await session.perform(.startTask(StartTask(taskId: task.id, agentId: nil)))
    }
    func statuses() -> [TaskStatus] { session.overview.tasks(in: project.id).map(\.status) }
    try await wait(for: "the pull requests") {
        statuses() == [.readyToMerge, .readyToMerge]
    }
    #expect(session.overview.status(of: project) == .readyToMerge)

    for task in tasks {
        let pull = try #require(session.overview.pullRequests(of: task.id).first)
        let commit = try #require(pull.details?.commit)
        await session.perform(
            .mergePullRequest(
                MergePullRequest(pullRequestId: pull.id, commit: commit, method: .squash)))
    }
    try await wait(for: "the merges") { statuses() == [.done, .done] }
}

@Test @MainActor func aSearchEndsWhenTheConnectionDoes() async throws {
    let example = try await ExampleServer.make()
    let session = ServerSession(server: example.saved, connect: example.connect)
    #expect(await session.findTickets("") == .failure(SearchFailure(message: "Not connected.")))
}

@Test @MainActor func newChatsBeginInTheStartFolder() async throws {
    let example = try await ExampleServer.make()
    let session = ServerSession(server: example.saved, connect: example.connect)
    session.start()
    defer { session.stop() }
    try await wait(for: "the connection") { session.status == .online }

    let folder = try #require(try await session.findFolders("/work/sh", repositoriesOnly: false).get().first)
    #expect(folder.name == "shop")
    #expect(folder.parent == "/work")
    await session.perform(
        .editSettings(EditSettings(startFolder: folder.path, defaultAgentId: "codex", agentDefaults: nil)))
    try await wait(for: "the settings") { session.overview.settings.startFolder == "/work/shop" }
    #expect(session.defaultAgentId == "codex")

    let create = CreateChat(
        agentId: "codex", folder: nil, title: nil, projectId: nil, taskId: nil, settings: nil)
    guard case .chatCreated(let created) = await session.perform(.createChat(create)) else {
        throw Failed(description: "The chat was not created")
    }
    try await wait(for: "the chat") {
        session.overview.chats[created.chatId]?.folder == "/work/shop"
    }

    let wrong = EditSettings(startFolder: "/nowhere", defaultAgentId: nil, agentDefaults: nil)
    guard case .failed(let failure) = await session.perform(.editSettings(wrong)) else {
        throw Failed(description: "A folder that does not exist was accepted")
    }
    #expect(failure.reason == .invalid)
}
