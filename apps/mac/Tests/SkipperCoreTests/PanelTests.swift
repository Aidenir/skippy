import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@Suite struct PanelTests {
    private let one = PanelContent.terminal("one")
    private let two = PanelContent.terminal("two")

    @Test func aTerminalGoesBelowTheChatAndTheNextOneBesideIt() {
        let first = PanelNode.standard.adding(terminal: "one")
        #expect(
            first
                == .split(
                    .vertical,
                    [.init(.standard, weight: 2), .init(.tabs([one], selected: 0), weight: 1)]))
        #expect(first.frontTerminal == "one")

        let second = first.adding(terminal: "two")
        #expect(second.contents == [.chat, one, two])
        #expect(second.frontTerminal == "two")
        #expect(second.selecting(one).frontTerminal == "one")
        // One that is there already only comes to the front.
        #expect(second.adding(terminal: "one") == second.selecting(one))
    }

    @Test func aPanelLeavesWithItsLastTerminal() {
        let both = PanelNode.standard.adding(terminal: "one").adding(terminal: "two")
        let left = both.keeping { $0 != two }
        #expect(left == PanelNode.standard.adding(terminal: "one"))
        #expect(left.keeping { $0 != one } == .standard)
        #expect(both.keeping { _ in true } == both)
        #expect(both.keeping { _ in false } == .standard)
    }

    @Test func theTabInFrontStaysInFront() {
        let tabs = PanelNode.tabs([.chat, one, two], selected: 2)
        #expect(tabs.keeping { $0 != one } == .tabs([.chat, two], selected: 1))
        #expect(tabs.keeping { $0 != two } == .tabs([.chat, one], selected: 1))
        #expect(tabs.keeping { $0 != .chat } == .tabs([one, two], selected: 1))
    }

    @Test func savingFollowsTheKeyboard() {
        let a = PanelContent.file("a.ts")
        let b = PanelContent.file("b.ts")
        let layout = PanelNode.standard.adding(file: a).adding(file: b)
            .moving(b, to: .side(.right, of: a))
        #expect(layout.frontFile(focused: a) == "a.ts")
        #expect(layout.frontFile(focused: b) == "b.ts")
        #expect(layout.frontFile(focused: .chat) == nil)
        #expect(layout.frontFile(focused: .file("closed.ts")) == nil)
    }

    @Test func filesGoToTheRightAndTerminalsStayBelow() {
        let layout = PanelNode.standard.adding(terminal: "one").adding(file: .files)
            .adding(file: .file("src/a:b.ts"))
        #expect(layout.front == [.chat, one, .file("src/a:b.ts")])
        #expect(layout.frontFile(focused: .chat) == "src/a:b.ts")
        let left = layout.keeping { $0 != .file("src/a:b.ts") }
        #expect(left.front == [.chat, one, .files])
        #expect(left.frontFile(focused: nil) == nil)
        #expect(layout.adding(terminal: "two").front == [.chat, two, .file("src/a:b.ts")])
        for content in layout.contents {
            #expect(PanelContent(rawValue: content.rawValue) == content)
        }
        #expect(PanelContent(rawValue: "something new") == nil)
    }

    @Test func layoutsAreSavedAndOldOnesStillOpen() throws {
        let layout = PanelNode.standard.adding(terminal: "one")
        let data = try JSONEncoder().encode(layout)
        #expect(try JSONDecoder().decode(PanelNode.self, from: data) == layout)
        let old = #"{"tabs":{"_0":["chat"],"selected":0}}"#
        #expect(try JSONDecoder().decode(PanelNode.self, from: Data(old.utf8)) == .standard)
    }

    @Test func aTerminalOpensWhereTheChatWorks() {
        func chat(_ id: ChatId, task: TaskId? = nil, project: ProjectId? = "p") -> Chat {
            Chat(
                id: id, projectId: project, taskId: task, title: id, agentId: "claude",
                nextAgentId: nil,
                settings: ChatSettings(model: nil, effort: nil, planFirst: false, fast: false),
                folder: "/\(id)", status: .idle, archived: false, context: nil, createdAt: 0,
                updatedAt: 0)
        }
        func worktree(_ id: WorktreeId, _ state: WorktreeState) -> Change {
            .worktree(
                Worktree(
                    id: id, projectId: "p", taskId: "t", repositoryId: "r", folder: "/\(id)",
                    branch: id, state: state, setup: nil, createdAt: 0))
        }
        var overview = Overview()
        overview.apply(
            .project(
                Project(
                    id: "p", title: "", chatId: "main", agentId: "claude",
                    repositoryIds: [], startFolder: nil, ticketId: nil, pinned: false, archived: false,
                    automaticFixes: false, createdAt: 0, updatedAt: 0)))
        let task = chat("task", task: "t")
        #expect(overview.terminalPlace(for: chat("quick", project: nil)) == .folder("/quick"))
        #expect(overview.terminalPlace(for: chat("main")) == .project("p"))
        #expect(overview.terminalPlace(for: task) == .folder("/task"))
        overview.apply(worktree("w1", .creating))
        #expect(overview.terminalPlace(for: task) == .folder("/task"))
        overview.apply(worktree("w1", .ready))
        #expect(overview.terminalPlace(for: task) == .worktree("w1"))
        overview.apply(worktree("w2", .ready))
        #expect(overview.terminalPlace(for: task) == .folder("/task"))
    }
}
