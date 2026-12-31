import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI
import Testing

@testable import Skipper

/// The four buttons at the top right of the window.
@Suite @MainActor struct ViewToggleTests {
    private func example() async throws -> (AppModel, Project) {
        let model = AppModel()
        await model.openExample()
        for _ in 0..<200 where model.session?.status != .online {
            try await Task.sleep(for: .milliseconds(20))
        }
        let project = try #require(
            model.session?.overview.projects.values.first { $0.name == "Gift cards" })
        model.destination = .chat(project.chatId)
        return (model, project)
    }

    @Test func tasksGoBackToTheChatTheyWereOpenedFrom() async throws {
        let (model, project) = try await example()
        let taskChat = try #require(
            model.session?.overview.chats.values.first {
                $0.projectId == project.id && $0.taskId != nil
            })
        for id in [project.chatId, taskChat.id] {
            model.destination = .chat(id)
            #expect(AppAction.toggleTasks.isEnabled(in: model))
            AppAction.toggleTasks.run(in: model)
            #expect(model.destination == .tasks(project.id))
            #expect(model.showsTasks)
            AppAction.toggleTasks.run(in: model)
            #expect(model.destination == .chat(id))
        }
        // Also when something else than the button opened the list.
        model.destination = .chat(project.chatId)
        model.destination = .tasks(project.id)
        AppAction.toggleTasks.run(in: model)
        #expect(model.destination == .chat(project.chatId))
    }

    @Test func everyButtonWorksBesideTheTasks() async throws {
        let (model, project) = try await example()
        let buttons = [
            AppAction.toggleTasks, .toggleFiles, .toggleTerminals, .toggleChatSidebar,
        ]
        AppAction.toggleTasks.run(in: model)
        for button in buttons { #expect(button.isEnabled(in: model), "\(button)") }
        AppAction.toggleFiles.run(in: model)
        #expect(model.destination == .chat(project.chatId))
        #expect(model.showsFiles)
        AppAction.toggleFiles.run(in: model)
        #expect(!model.showsFiles)
        #expect(model.destination == .chat(project.chatId))
    }

    @Test func theTerminalButtonOpensOnlyOne() async throws {
        let (model, project) = try await example()
        let chat = try #require(model.session?.overview.chats[project.chatId])
        func terminals() -> Int {
            model.session?.overview.terminals(beside: chat).count ?? 0
        }
        let before = terminals()
        for _ in 0..<3 { AppAction.toggleTerminals.run(in: model) }
        for _ in 0..<200 where !model.showsTerminals {
            try await Task.sleep(for: .milliseconds(20))
        }
        for _ in 0..<4 {
            AppAction.toggleTerminals.run(in: model)
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(model.showsTerminals)
        #expect(terminals() == max(before, 1))
    }

    @Test func hiddenTerminalsKeepRunning() async throws {
        let (model, project) = try await example()
        func wait(until isDone: () -> Bool) async throws {
            for _ in 0..<200 where !isDone() { try await Task.sleep(for: .milliseconds(20)) }
            #expect(isDone())
        }
        AppAction.toggleTerminals.run(in: model)
        try await wait { model.showsTerminals }
        let chat = try #require(model.session?.overview.chats[project.chatId])
        let terminals = model.layout(of: chat).contents.filter(\.isTerminal)
        let terminal = try #require(terminals.first)
        // The user moved it, and that place has to survive.
        let moved = try #require(model.layout(of: chat).moving(terminal, toward: .up))
        model.preferences.setLayout(moved, for: chat.id)

        AppAction.toggleTerminals.run(in: model)
        #expect(!model.showsTerminals)
        #expect(!model.hiddenTerminals(of: chat).isEmpty)
        AppAction.toggleTerminals.run(in: model)
        #expect(model.layout(of: chat) == moved)
    }

    @Test func detailsCanBeAskedForInAChatWithNothingInThem() async throws {
        let (model, _) = try await example()
        let chat = try #require(
            model.session?.overview.chats.values.first { $0.projectId == nil })
        model.destination = .chat(chat.id)
        AppAction.toggleChatSidebar.run(in: model)
        #expect(model.allowsDetails && model.openedDetails == [chat.id])
        // The chat's view says so once it has drawn them.
        model.detailsOnScreen = chat.id
        #expect(model.showsDetails)
        AppAction.toggleChatSidebar.run(in: model)
        #expect(!model.allowsDetails && model.openedDetails.isEmpty)
    }

    /// Draws the chat too narrow for the details to have a place of their own.
    @Test func detailsOpenAndCloseInANarrowPanel() async throws {
        let (model, project) = try await example()
        let session = try #require(model.session)
        let chat = try #require(session.overview.chats[project.chatId])
        let host = NSHostingView(rootView: ChatView(session: session, chat: chat).environment(model))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 500, height: 600), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.close() }

        func wait(until isDone: () -> Bool) async throws {
            for _ in 0..<100 where !isDone() {
                host.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(20))
            }
            #expect(isDone())
        }
        for _ in 0..<10 {
            host.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(!model.showsDetails)
        AppAction.toggleChatSidebar.run(in: model)
        try await wait { model.showsDetails }
        AppAction.toggleChatSidebar.run(in: model)
        try await wait { !model.showsDetails }
        AppAction.toggleChatSidebar.run(in: model)
        try await wait { model.showsDetails }
    }
}
