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

@Test @MainActor func aPageShowsUpWhileItRuns() async throws {
    let example = try await ExampleServer.make(pace: .milliseconds(1))
    let saved = SavedServer(
        name: "Home", address: "home.example:7171", fingerprint: example.saved.fingerprint,
        deviceId: example.saved.deviceId, key: example.saved.key)
    let session = ServerSession(server: saved, connect: example.connect)
    session.start()
    defer { session.stop() }
    try await wait { session.status == .online }
    let project = try #require(session.overview.projects.values.first { $0.title == "Gift cards" })
    let chat = try #require(session.overview.chats[project.chatId])
    #expect(session.overview.webPages(beside: chat).map(\.port) == [3000, 5173])

    let page = await example.server.addWebPage(at: 8080, in: chat.id)
    try await wait { session.overview.webPages[page.id] != nil }
    let palette = Palette(commands: [], session: session, project: nil, pause: .zero)
    palette.text = "8080"
    #expect(palette.hits.first?.id == .webPage(page.id))
    #expect(palette.hits.first?.entry.title == "home.example:8080")
    palette.close()

    let gone = WebPage(
        id: page.id, projectId: page.projectId, taskId: page.taskId, chatId: page.chatId,
        terminalId: nil, port: page.port, onlyLocal: page.onlyLocal, open: false)
    await example.server.set(gone)
    try await wait { session.overview.webPages[page.id] == nil }
}
