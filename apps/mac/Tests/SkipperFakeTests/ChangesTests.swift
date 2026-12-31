import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

private struct TimedOut: Error {}

@MainActor @Suite struct ChangesTests {
    private let path = "src/gift-cards/balance.ts"

    private func open() async throws -> CodeChanges {
        let example = try await ExampleServer.make(pace: .milliseconds(1))
        let session = ServerSession(server: example.saved, connect: example.connect)
        session.start()
        for _ in 0..<1000 where session.status != .online {
            try await Task.sleep(for: .milliseconds(5))
        }
        guard let pull = session.overview.pullRequests.values.first else { throw TimedOut() }
        let changes = CodeChanges(source: .pullRequest(pull.id), session: session)
        await changes.reload()
        return changes
    }

    private func lines(of changes: CodeChanges) -> [DiffLine] {
        guard case .parts(let parts) = changes.content(of: path) else { return [] }
        return parts.flatMap(\.lines)
    }

    @Test func theFirstFileIsOpenAndLinesHaveTheirNumbers() async throws {
        let changes = try await open()
        defer { changes.session.stop() }
        #expect(changes.files?.count == 3)
        #expect(changes.open == [path])
        let lines = lines(of: changes)
        #expect(lines.map(\.id) == Array(0..<lines.count))
        let removed = try #require(lines.first { $0.kind == .removed })
        #expect(removed.oldNumber == 11 && removed.newNumber == nil)
        #expect(lines.filter { $0.kind == .added }.map(\.newNumber) == [11, 12, 20, 21])
        #expect(lines.last?.oldNumber == 20 && lines.last?.newNumber == 22)

        await changes.toggle("public/logo.png")
        guard case .note = changes.content(of: "public/logo.png") else {
            Issue.record("a picture has no lines")
            return
        }
    }

    @Test func aCommentCoversTheLinesInBetween() async throws {
        let changes = try await open()
        defer { changes.session.stop() }
        let lines = lines(of: changes)
        changes.comment(on: lines[4], in: path)
        changes.draft?.text = "Why?"
        changes.comment(on: lines[2], in: path, extends: true)
        #expect(changes.draft?.lines == Array(lines[2...4]))
        #expect(changes.draft?.place == "lines 11 to 12")
        #expect(changes.draft?.text == "Why?")

        // Another line keeps what was typed for the first ones.
        changes.comment(on: lines[2], in: path)
        #expect(changes.comments.map(\.text) == ["Why?"])
        #expect(changes.draft?.place == "removed line 11")
        changes.finishDraft()
        #expect(changes.comments.count == 1)
        #expect(changes.draft == nil)

        // Neither a cancelled change nor an emptied one loses the comment.
        for text in ["Something else", " "] {
            changes.edit(try #require(changes.comments.first))
            #expect(changes.comments.isEmpty)
            changes.draft?.text = text
            if text == " " { changes.finishDraft() } else { changes.cancelDraft() }
            #expect(changes.comments.map(\.text) == ["Why?"])
        }
        changes.edit(try #require(changes.comments.first))
        changes.draft?.text = "Why this?"
        changes.finishDraft()
        #expect(changes.comments.map(\.text) == ["Why this?"])

        // A closed file has no line to show the comment at, but the comment is still there.
        let comment = try #require(changes.comments.first)
        #expect(changes.line(for: comment) == lines[4])
        await changes.toggle(path)
        #expect(changes.line(for: comment) == nil)
    }

    @Test func aCommentLeavesLinesThatHaveChanged() async throws {
        let changes = try await open()
        defer { changes.session.stop() }
        let lines = lines(of: changes)
        #expect(changes.line(for: LineComment(path: path, lines: Array(lines[2...4]))) == lines[4])
        // The last line is still the same, but one before it is not.
        let old = DiffLine(
            id: 3, hunk: 0, kind: .added, text: "something else", oldNumber: nil, newNumber: 11)
        #expect(changes.line(for: LineComment(path: path, lines: [lines[2], old, lines[4]])) == nil)
    }

    @Test func commentsGoToTheAgentAsOneMessage() async throws {
        let changes = try await open()
        defer { changes.session.stop() }
        let session = changes.session
        let chat = try #require(session.overview.chatsByActivity.first)
        changes.comment(on: lines(of: changes)[3], in: path)
        changes.draft?.text = " Round this down. "
        changes.send(to: chat.id, about: "pull request #31")
        #expect(changes.comments.isEmpty && changes.draft == nil)
        #expect(
            session.outgoing.map(\.text) == [
                """
                My comments on pull request #31:

                `src/gift-cards/balance.ts`, line 11:
                ```diff
                +  const used = Math.min(card.cents, order.total);
                ```
                Round this down.
                """
            ])
        // Nothing is sent without a comment.
        changes.send(to: chat.id, about: "pull request #31")
        #expect(session.outgoing.count <= 1)
    }

    @Test func aQuoteWithAFenceStaysAQuote() {
        let line = DiffPart.parts(
            of: TextChange(hunks: [
                Hunk(
                    oldStart: 1, newStart: 1, heading: nil,
                    lines: [ChangedLine(kind: .added, text: "```sh")])
            ]))[0].lines[0]
        let message = LineComment.message(
            [LineComment(path: "README.md", lines: [line], text: "No")], about: "docs")
        #expect(message.contains("````diff\n+```sh\n````\nNo"))
    }

    @Test func aPanelWithChangesIsFoundAgain() {
        for source in [ChangesSource.worktree("a:b"), .pullRequest("31")] {
            let content = PanelContent.changes(source)
            #expect(PanelContent(rawValue: content.rawValue) == content)
        }
    }
}
