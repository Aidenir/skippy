import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

private struct WaitedTooLong: Error {}

@MainActor
private func wait(until condition: () -> Bool) async throws {
    for _ in 0..<1000 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(10))
    }
    throw WaitedTooLong()
}

/// The palette on top of the example server.
@Suite @MainActor struct PaletteSearchTests {
    let commands = [
        PaletteEntry(.action("newTask"), title: "New Task…"),
        PaletteEntry(.action("stopAgent"), title: "Stop Agent…"),
    ]

    private func connected() async throws -> ServerSession {
        let example = try await ExampleServer.make(pace: .milliseconds(1))
        let session = ServerSession(server: example.saved, connect: example.connect)
        session.start()
        try await wait { session.status == .online }
        return session
    }

    private func palette(_ session: ServerSession, in project: Project? = nil) -> Palette {
        Palette(commands: commands, session: session, project: project, pause: .zero)
    }

    @Test func itOpensWithWhatIsRecentAndEveryAction() async throws {
        let session = try await connected()
        defer { session.stop() }
        let palette = palette(session)
        #expect(palette.hits.count > commands.count)
        #expect(palette.hits.suffix(2).map(\.id) == commands.map(\.id))
        #expect(palette.selection == palette.hits.first?.id)
        palette.move(by: -1)
        #expect(palette.selection == .action("stopAgent"))
        palette.move(by: 1)
        #expect(palette.selection == palette.hits.first?.id)
    }

    @Test func everythingWithANameIsFound() async throws {
        let session = try await connected()
        defer { session.stop() }
        let palette = palette(session)
        let entries = session.overview.paletteEntries
        #expect(entries.count > 5)
        for entry in entries {
            palette.text = entry.title
            #expect(palette.hits.contains { $0.id == entry.id }, "\(entry.title)")
        }
        palette.close()
    }

    @Test func messagesFollowTheTitles() async throws {
        let session = try await connected()
        defer { session.stop() }
        let created = await session.perform(
            .createChat(
                CreateChat(
                    agentId: "claude", folder: "/work", title: "Zebra", projectId: nil,
                    taskId: nil, settings: nil)))
        guard case .chatCreated(let chat) = created else { throw WaitedTooLong() }
        session.sendMessage("Which **zebras** are `quaggas`?", to: chat.chatId)
        try await wait { session.overview.chats[chat.chatId]?.status == .idle }

        let palette = palette(session)
        palette.text = "zebra"
        #expect(palette.isSearching)
        #expect(palette.selection == .chat(chat.chatId))
        try await wait { !palette.isSearching }
        // The message arriving does not move what is selected.
        #expect(palette.selection == .chat(chat.chatId))
        #expect(!palette.messages.isEmpty)
        let excerpts = palette.messages.compactMap { $0.excerpt?.map(\.text).joined() }
        #expect(excerpts.contains { $0.contains("Which zebras are quaggas?") })
        #expect(palette.messages.allSatisfy { $0.excerpt?.contains { $0.matches } == true })

        // Only a message has this word, so nothing is selected until the server has answered.
        palette.text = "quagga"
        #expect(palette.selected == nil)
        try await wait { !palette.isSearching }
        guard case .message(let id, _, _) = palette.selection else { throw WaitedTooLong() }
        #expect(id == chat.chatId)
    }

    @Test func anOldMessageIsLoadedToShowIt() async throws {
        let session = try await connected()
        defer { session.stop() }
        let created = await session.perform(
            .createChat(
                CreateChat(
                    agentId: "claude", folder: "/work", title: nil, projectId: nil, taskId: nil,
                    settings: nil)))
        guard case .chatCreated(let chat) = created else { throw WaitedTooLong() }
        // How many answers come depends on the timing, so these alone fill more than a page.
        for number in 0..<(Int(ServerSession.pageSize) + 50) {
            session.sendMessage(number == 0 ? "The quagga" : "\(number)", to: chat.chatId)
        }
        let palette = palette(session)
        try await wait { session.outgoing.allSatisfy { $0.itemId != nil } }
        try await wait { session.overview.chats[chat.chatId]?.status == .idle }
        palette.text = "the quagga"
        try await wait { !palette.isSearching }
        // The example agent repeats what the user said.
        guard case .message(_, let id, let position)? = palette.messages.last?.id else {
            throw WaitedTooLong()
        }
        // Not opened before, so only its newest page is loaded at first.
        #expect(await session.load(back: position, in: chat.chatId))
        let timeline = try #require(session.timeline(for: chat.chatId).timeline)
        #expect(timeline.items.count > Int(ServerSession.pageSize))
        #expect(timeline.items.contains { $0.id == id })
        #expect(await session.load(back: 0, in: chat.chatId) == false)
    }

    @Test func textThatFitsNothingCanBeUsed() async throws {
        let session = try await connected()
        defer { session.stop() }
        let project = try #require(session.overview.projectsByActivity.first)
        let palette = palette(session, in: project)
        palette.text = "  elephants on parade "
        #expect(palette.selected == nil)
        try await wait { !palette.isSearching }
        #expect(
            palette.all.map(\.id) == [
                .send("elephants on parade", to: project.chatId),
                .newTask("elephants on parade", in: project.id),
            ])
        #expect(palette.selection == palette.all.first?.id)

        // Without a project there is nobody to send it to.
        let other = self.palette(session)
        other.text = "elephants on parade"
        try await wait { !other.isSearching }
        #expect(other.all.isEmpty)
        #expect(other.selected == nil)
        other.move(by: 1)
    }
}
