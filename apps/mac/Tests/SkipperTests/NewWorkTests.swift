import SkipperCore
import SkipperProtocol
import Testing

@testable import Skipper

/// New projects and quick chats, which begin with their first message.
@Suite @MainActor struct NewWorkTests {
    private func example() async throws -> (AppModel, ServerSession) {
        let model = AppModel()
        await model.openExample()
        try await wait { model.session?.status == .online }
        return (model, try #require(model.session))
    }

    private func wait(until isDone: () -> Bool) async throws {
        for _ in 0..<200 where !isDone() { try await Task.sleep(for: .milliseconds(20)) }
        #expect(isDone())
    }

    @Test func nothingIsMadeBeforeTheFirstMessage() async throws {
        let (model, session) = try await example()
        let projects = session.overview.projects.count
        let chats = session.overview.chats.count
        AppAction.newProject.run(in: model)
        #expect(model.destination == .newWork)
        #expect(!model.canStartWork(on: session))
        await model.startWork(on: session)
        model.changeDraft(in: model.newWorkId(on: session)) { $0.text = "Later" }
        model.destination = .allProjects
        AppAction.newChat.run(in: model)
        #expect(model.work(on: session).kind == .chat)
        #expect(model.drafts[model.newWorkId(on: session)]?.text == "Later")
        #expect(session.overview.projects.count == projects)
        #expect(session.overview.chats.count == chats)
    }

    @Test func theFirstMessageStartsAProjectWithItsRepositories() async throws {
        let (model, session) = try await example()
        AppAction.newProject.run(in: model)
        model.changeDraft(in: model.newWorkId(on: session)) {
            $0.text = "Move the button in @/work/new "
            $0.pickedRepositories = ["/work/new", "/work/search"]
        }
        await model.startWork(on: session)
        try await wait { model.project != nil }
        let project = try #require(model.project)
        #expect(session.overview.repositories(of: project).map(\.folder) == ["/work/new"])
        #expect(project.startFolder == session.overview.settings.startFolder)
        #expect(model.drafts[model.newWorkId(on: session)] == nil)
        #expect(!model.work(on: session).isStarting)

        // One more, later.
        session.add(repositories: ["/work/search"], to: project.id) { Issue.record("\($0)") }
        try await wait {
            session.overview.projects[project.id].map {
                session.overview.repositories(of: $0).count == 2
            } ?? false
        }
    }

    @Test func aTicketIsEnoughForAProject() async throws {
        let (model, session) = try await example()
        let ticket = try #require(try await session.findTickets("SHOP-60").get().first)
        AppAction.newProject.run(in: model)
        model.changeWork(on: session) { $0.ticket = ticket }
        #expect(model.canStartWork(on: session))
        #expect(model.work(on: session).firstMessage(Draft()) == "Start on SHOP-60.")
        model.changeWork(on: session) { $0.kind = .chat }
        #expect(!model.canStartWork(on: session))
    }

    @Test func aMessageThatStartsNothingIsKept() async throws {
        let (model, session) = try await example()
        AppAction.newChat.run(in: model)
        model.changeWork(on: session) { $0.place = .folder("nowhere") }
        model.changeDraft(in: model.newWorkId(on: session)) { $0.text = "Look around" }
        await model.startWork(on: session)
        #expect(model.destination == .newWork)
        #expect(model.work(on: session).failure != nil)
        #expect(model.drafts[model.newWorkId(on: session)]?.text == "Look around")
        #expect(model.canStartWork(on: session))
    }

    @Test func chatsOfProjectsAreNotQuickChats() async throws {
        let (_, session) = try await example()
        let listed = session.overview.allQuickChats
        #expect(!listed.isEmpty)
        #expect(listed.allSatisfy { $0.projectId == nil })
        #expect(listed.count < session.overview.chats.count)
    }
}
