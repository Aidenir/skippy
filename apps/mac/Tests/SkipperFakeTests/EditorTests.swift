import Foundation
import SkipperCore
import SkipperProtocol
import Testing

@testable import SkipperFake

private struct TimedOut: Error {}

@MainActor @Suite struct EditorTests {
    private let path = "src/orders.ts"

    private func connect(to example: ExampleServer) async throws -> ServerSession {
        let session = ServerSession(server: example.saved, connect: example.connect)
        session.start()
        for _ in 0..<1000 where session.status != .online {
            try await Task.sleep(for: .milliseconds(5))
        }
        return session
    }

    private func open() async throws -> (ChatFiles, FakeServer) {
        let example = try await ExampleServer.make(pace: .milliseconds(1))
        let session = try await connect(to: example)
        guard let chat = session.overview.chatsByActivity.first else { throw TimedOut() }
        return (ChatFiles(session: session, chat: chat), example.server)
    }

    @Test func foldersOpenInTheList() async throws {
        let (files, server) = try await open()
        defer { files.session.stop() }
        #expect(files.rows == nil)
        await files.reload()
        #expect(files.rows?.map(\.name) == ["public", "src", "README.md", "package.json"])
        await files.toggle("src")
        await files.toggle("src/gift-cards")
        let rows = files.rows ?? []
        #expect(rows.first { $0.path == "src/gift-cards/balance.ts" }?.depth == 2)

        await server.change(file: "src/new.ts", to: "")
        await files.reload()
        #expect(files.rows?.contains { $0.path == "src/new.ts" } == true)
        await files.toggle("src")
        #expect(files.rows?.count == 4)
    }

    @Test func whatWasTypedSurvivesPairingAgain() async throws {
        let example = try await ExampleServer.make(pace: .milliseconds(1))
        let old = try await connect(to: example)
        let chat = try #require(old.overview.chatsByActivity.first)
        let files = ChatFiles(session: old, chat: chat)
        let document = files.document(path)
        await document.reload()
        document.text += "// mine\n"
        old.stop()

        let new = try await connect(to: example)
        defer { new.stop() }
        files.move(to: new)
        #expect(files.document(path) === document)
        #expect(document.isEdited)
        await document.save()
        #expect(!document.isEdited)
        #expect(await example.server.files.texts[path]?.hasSuffix("// mine\n") == true)
    }

    @Test func aFileIsEditedAndSaved() async throws {
        let (files, server) = try await open()
        defer { files.session.stop() }
        let document = files.document(path)
        #expect(document.state == .loading)
        await document.reload()
        #expect(document.state == .text)
        #expect(!document.isEdited)
        #expect(document.generation == 1)

        document.text += "// more\n"
        #expect(files.unsaved.map(\.path) == [path])
        // Looking at the file again does not lose what was typed.
        await document.reload()
        #expect(document.isEdited)
        await document.save()
        #expect(!document.isEdited)
        #expect(document.generation == 1)
        #expect(await server.files.texts[path]?.hasSuffix("// more\n") == true)

        // What someone else changes shows up when nothing was typed.
        await server.change(file: path, to: "e\u{301}")
        await document.reload()
        #expect(document.generation == 2)
        // This looks the same, but is another text.
        document.text = "\u{e9}"
        #expect(document.isEdited)
    }

    @Test func bothVersionsAreKeptWhenTheFileChanged() async throws {
        let (files, server) = try await open()
        defer { files.session.stop() }
        let document = files.document(path)
        await document.reload()
        document.text = "mine"
        await server.change(file: path, to: "theirs")
        await document.save()
        guard case .changed(let theirs) = document.conflict else {
            Issue.record("no conflict")
            return
        }
        #expect(theirs.text == "theirs")
        #expect(document.text == "mine")
        #expect(await server.files.texts[path] == "theirs")
        // Saving once more is not a yes to replacing it.
        await document.save()
        #expect(await server.files.texts[path] == "theirs")

        await document.keepMine()
        #expect(document.conflict == nil)
        #expect(await server.files.texts[path] == "mine")

        document.text = "mine again"
        await server.change(file: path, to: "theirs again")
        await document.save()
        document.takeTheirs()
        #expect(document.text == "theirs again")
        #expect(!document.isEdited)

        document.text = "last"
        await server.change(file: path, to: nil)
        await document.save()
        #expect(document.conflict == .gone)
        await document.keepMine()
        #expect(await server.files.texts[path] == "last")
    }

    @Test func filesThatCannotBeEditedSaySo() async throws {
        let (files, _) = try await open()
        defer { files.session.stop() }
        let picture = files.document("public/logo.png")
        await picture.reload()
        #expect(picture.state == .binary)
        let missing = files.document("nothing.ts")
        await missing.reload()
        #expect(missing.state == .failed("That is not there any more."))
        files.session.stop()
    }
}
