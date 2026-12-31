import Foundation
import SkipperProtocol
import Testing

@testable import SkipperCore

private func page(
    _ port: UInt16, projectId: ProjectId? = nil, taskId: TaskId? = nil, chatId: ChatId? = nil,
    terminalId: TerminalId? = nil, onlyLocal: Bool = false, open: Bool = true
) -> WebPage {
    WebPage(
        id: "\(port)", projectId: projectId, taskId: taskId, chatId: chatId,
        terminalId: terminalId, port: port, onlyLocal: onlyLocal, open: open)
}

private func chat(_ id: ChatId, projectId: ProjectId? = nil, taskId: TaskId? = nil) -> Chat {
    Chat(
        id: id, projectId: projectId, taskId: taskId, title: "Chat \(id)", agentId: "claude",
        nextAgentId: nil,
        settings: ChatSettings(model: nil, effort: nil, planFirst: false, fast: false),
        folder: "/work", status: .idle, archived: false, context: nil, createdAt: 0, updatedAt: 0)
}

private func server(_ address: String) -> SavedServer {
    SavedServer(
        name: "Server", address: address, fingerprint: "", deviceId: "",
        key: DeviceKey.makeSoftware())
}

@Test func aPageOpensAtTheAddressOfItsServer() {
    let open = page(3000)
    let onlyLocal = page(5173, onlyLocal: true)

    let here = server("127.0.0.1:7171")
    #expect(here.url(of: open)?.absoluteString == "http://localhost:3000")
    #expect(here.url(of: onlyLocal)?.absoluteString == "http://localhost:5173")
    #expect(here.name(of: onlyLocal) == "localhost:5173")

    let home = server("100.64.0.7:7171")
    #expect(home.url(of: open)?.absoluteString == "http://100.64.0.7:3000")
    #expect(home.name(of: open) == "100.64.0.7:3000")
    #expect(home.url(of: onlyLocal) == nil)
    #expect(home.name(of: onlyLocal) == "localhost:5173")

    #expect(server("[fd7a::1]:7171").url(of: open)?.absoluteString == "http://[fd7a::1]:3000")
    #expect(server("in this app").url(of: open) == nil)
}

@Test func pagesShowBesideTheChatTheyBelongTo() {
    let main = chat("main", projectId: "project")
    let task = chat("task", projectId: "project", taskId: "a")
    let quick = chat("quick")
    var overview = Overview()
    for chat in [main, task, quick] { overview.apply(.chat(chat)) }
    func terminal(_ id: TerminalId, taskId: TaskId? = nil, projectId: ProjectId? = nil) -> Terminal {
        Terminal(
            id: id, projectId: projectId, taskId: taskId, title: "zsh", folder: "/work",
            columns: 80, rows: 24, state: .running, createdAt: 0)
    }
    overview.apply(.terminal(terminal("quick shell")))
    overview.apply(.terminal(terminal("task shell", taskId: "a", projectId: "project")))
    for page in [
        page(4, projectId: "project", chatId: "main"),
        page(3, projectId: "project", taskId: "a", chatId: "task"),
        page(2, projectId: "project", taskId: "a", terminalId: "task shell"),
        page(1, terminalId: "quick shell"),
    ] { overview.apply(.webPage(page)) }

    #expect(overview.webPages(beside: main).map(\.port) == [2, 3, 4])
    #expect(overview.webPages(beside: task).map(\.port) == [2, 3])
    #expect(overview.webPages(beside: quick).map(\.port) == [1])
    #expect(overview.origin(of: page(3, chatId: "task")) == "Chat task")
    #expect(overview.origin(of: page(1, terminalId: "quick shell")) == "Terminal zsh")

    // It leaves once it is gone.
    overview.apply(.webPage(page(1, terminalId: "quick shell", open: false)))
    #expect(overview.webPages(beside: quick).isEmpty)
}
