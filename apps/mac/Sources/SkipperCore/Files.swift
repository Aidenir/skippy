import Foundation
import Observation
import SkipperProtocol

/// The files of one chat that are open, and the list to pick one from.
@MainActor @Observable
public final class ChatFiles {
    public let folder: String
    @ObservationIgnored private var documents: [String: OpenFile] = [:]
    /// Missing until the folder has been read.
    private var contents: [String: FolderState] = [:]
    private var openFolders: Set<String> = [""]

    @ObservationIgnored public private(set) var session: ServerSession
    @ObservationIgnored private let place: FilesPlace

    enum FolderState: Equatable {
        case loaded(FolderContents)
        case failed(String)
    }

    /// A line in the list of files.
    public struct Row: Identifiable, Equatable, Sendable {
        public enum Kind: Equatable, Sendable {
            case folder(isOpen: Bool)
            case file
            /// Something to say instead, such as why a folder could not be read.
            case note
        }

        public let path: String
        public let name: String
        public let depth: Int
        public let kind: Kind

        public var id: String { kind == .note ? path + "/" : path }
    }

    public init(session: ServerSession, chat: Chat) {
        self.session = session
        folder = chat.folder
        place = .chat(chat.id)
    }

    /// Goes on with a new connection to the same server, with what the user typed.
    public func move(to session: ServerSession) {
        self.session = session
        for document in documents.values { document.session = session }
    }

    // MARK: Open files

    public func document(_ path: String) -> OpenFile {
        if let document = documents[path] { return document }
        let document = OpenFile(path: path, place: place, session: session)
        documents[path] = document
        return document
    }

    public func forget(_ path: String) {
        documents[path] = nil
    }

    public var unsaved: [OpenFile] {
        documents.values.filter(\.isEdited).sorted { $0.path < $1.path }
    }

    /// The first of these that is there: the path itself, or the same path in one of the folders.
    public func find(_ path: String, under folders: [String]) async -> String {
        if folders.isEmpty { return path }
        for candidate in [path] + folders.map({ "\($0)/\(path)" }) {
            let query = ReadFileQuery(place: place, path: candidate)
            if case .file = await session.ask(.readFile(query)) { return candidate }
        }
        return path
    }

    // MARK: The list

    /// Nil while the folder itself is being read.
    public var rows: [Row]? {
        contents[""].map { _ in rows(in: "", depth: 0) }
    }

    private func rows(in folder: String, depth: Int) -> [Row] {
        func note(_ text: String) -> [Row] {
            [Row(path: folder, name: text, depth: depth, kind: .note)]
        }
        switch contents[folder] {
        case nil: return note("Loading…")
        case .failed(let message): return note(message)
        case .loaded(let contents):
            if contents.entries.isEmpty { return note("Nothing in here") }
            let rows = contents.entries.flatMap { entry in
                let path = folder.isEmpty ? entry.name : "\(folder)/\(entry.name)"
                let isOpen = openFolders.contains(path)
                let kind = entry.isFolder ? Row.Kind.folder(isOpen: isOpen) : .file
                let row = Row(path: path, name: entry.name, depth: depth, kind: kind)
                return [row] + (entry.isFolder && isOpen ? self.rows(in: path, depth: depth + 1) : [])
            }
            return contents.hasMore ? rows + note("There are more files than fit here") : rows
        }
    }

    public func toggle(_ folder: String) async {
        if openFolders.remove(folder) == nil {
            openFolders.insert(folder)
            await load(folder)
        }
    }

    /// Reads the open folders again. What is on screen stays until the answers are there.
    public func reload() async {
        for folder in openFolders.sorted() { await load(folder) }
    }

    private func load(_ folder: String) async {
        let query = ListFolderQuery(place: place, path: folder)
        switch await session.ask(.listFolder(query)) {
        case .folder(let found): contents[folder] = .loaded(found)
        case .failed(let failure): contents[folder] = .failed(failure.message)
        default: break
        }
    }
}

/// A file that is open in the editor.
@MainActor @Observable
public final class OpenFile {
    public enum State: Equatable, Sendable {
        case loading
        case text
        /// Named, but not opened.
        case binary, tooLarge
        case failed(String)
    }

    /// Someone else changed the file while the user was editing it.
    public enum Conflict: Equatable, Sendable {
        case changed(TextFile)
        case gone
        /// It is not text any more, or too large.
        case unreadable
    }

    public let path: String
    public private(set) var state = State.loading
    /// What the editor shows.
    public var text = ""
    public private(set) var conflict: Conflict?
    public private(set) var isSaving = false
    /// Why the last save did not work.
    public private(set) var failure: String?
    /// Counts up when the text was replaced by something else than typing.
    public private(set) var generation = 0
    /// The line to go to, once.
    public var goesToLine: Int?

    /// The view that edits it, which keeps what can be undone.
    @ObservationIgnored public var editor: AnyObject?

    /// What was last read or saved.
    private var saved: TextFile?
    @ObservationIgnored private let place: FilesPlace
    @ObservationIgnored fileprivate var session: ServerSession

    init(path: String, place: FilesPlace, session: ServerSession) {
        self.path = path
        self.place = place
        self.session = session
    }

    public var name: String { fileName(path) }

    public var isEdited: Bool {
        guard state == .text, let saved else { return false }
        return !text.isExactly(saved.text)
    }

    /// Reads the file, unless that would lose what the user typed.
    public func reload() async {
        if isEdited || isSaving { return }
        let before = text
        let outcome = await read()
        // The user can have typed something in the meantime.
        if isEdited || isSaving || !text.isExactly(before) { return }
        switch outcome {
        case .file(.text(let file)): show(file)
        case .file(.binary): state = .binary
        case .file(.tooLarge): state = .tooLarge
        // What is on screen is better than nothing while the server is away.
        case .failed(let failure) where state != .text || failure.reason != .wrongState:
            state = .failed(failure.message)
        default: break
        }
    }

    public func save() async {
        await save(over: saved?.version)
    }

    /// Saves the user's text in the place of what is there now.
    public func keepMine() async {
        switch conflict {
        case .changed(let theirs): await save(over: theirs.version)
        case .gone: await save(over: nil)
        case .unreadable, nil: break
        }
    }

    /// Lets go of what the user typed.
    public func takeTheirs() {
        guard case .changed(let theirs) = conflict else { return }
        show(theirs)
    }

    private func show(_ file: TextFile) {
        let isNew = state != .text || !text.isExactly(file.text)
        saved = file
        state = .text
        conflict = nil
        failure = nil
        guard isNew else { return }
        text = file.text
        generation += 1
    }

    private func save(over version: String?) async {
        guard state == .text, !isSaving else { return }
        isSaving = true
        defer { isSaving = false }
        failure = nil
        let sent = text
        let file = SaveFile(place: place, path: path, text: sent, version: version)
        switch await session.perform(.saveFile(file)) {
        case .fileSaved(let done):
            saved = TextFile(text: sent, version: done.version)
            conflict = nil
        case .fileChanged(let changed): await findConflict(isGone: changed.version == nil)
        case .failed(let failure): self.failure = failure.message
        default: failure = "The server gave an answer this app does not know."
        }
    }

    private func findConflict(isGone: Bool) async {
        if isGone {
            conflict = .gone
            return
        }
        switch await read() {
        case .file(.text(let theirs)): conflict = .changed(theirs)
        case .file: conflict = .unreadable
        case .failed(let failure) where failure.reason == .notFound: conflict = .gone
        case .failed(let failure): self.failure = failure.message
        default: break
        }
    }

    private func read() async -> QueryOutcome {
        await session.ask(.readFile(ReadFileQuery(place: place, path: path)))
    }
}

extension String {
    /// `==` also accepts text that only looks the same, which is a change in a file.
    fileprivate func isExactly(_ other: String) -> Bool {
        utf8.count == other.utf8.count && utf8.elementsEqual(other.utf8)
    }

    /// What the Tab key types in this file: a tab, or as many spaces as its lines start with.
    public var indentation: String {
        var spaces: Int?
        for line in split(maxSplits: 2000, whereSeparator: \.isNewline) {
            if line.first == "\t" { return "\t" }
            let count = line.prefix { $0 == " " }.count
            // One space is the middle of a block comment.
            if count > 1, count < line.count { spaces = min(spaces ?? count, count) }
        }
        return spaces.map { String(repeating: " ", count: min($0, 8)) } ?? "\t"
    }
}
