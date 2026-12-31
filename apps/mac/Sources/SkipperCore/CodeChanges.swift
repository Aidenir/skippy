import Foundation
import Observation
import SkipperProtocol

/// Where the changes in a panel come from.
public enum ChangesSource: Hashable, Codable, Sendable {
    case worktree(WorktreeId)
    case pullRequest(PullRequestId)

    var place: ChangesPlace {
        switch self {
        case .worktree(let id): .worktree(id)
        case .pullRequest(let id): .pullRequest(id)
        }
    }
}

extension Overview {
    /// What there is to look at for a chat. A pull request only counts when the task has no
    /// folder of its own any more, because the folder also has what is not pushed yet.
    public func changes(for chat: Chat) -> [ChangesSource] {
        guard let taskId = chat.taskId else { return [] }
        let folders = worktrees.values
            .filter { worktree in
                guard worktree.taskId == taskId else { return false }
                return switch worktree.state {
                case .ready, .kept: true
                default: false
                }
            }
            .sorted { ($0.createdAt, $0.id) < ($1.createdAt, $1.id) }
        if !folders.isEmpty { return folders.map { .worktree($0.id) } }
        return pullRequests(of: taskId).map { .pullRequest($0.id) }
    }
}

/// A line of a change, with its number in the old and in the new file.
public struct DiffLine: Identifiable, Equatable, Sendable {
    /// Its place in the change.
    public let id: Int
    public let hunk: Int
    public let kind: LineKind
    public let text: String
    public let oldNumber: Int?
    public let newNumber: Int?

    public init(
        id: Int, hunk: Int, kind: LineKind, text: String, oldNumber: Int?, newNumber: Int?
    ) {
        self.id = id
        self.hunk = hunk
        self.kind = kind
        self.text = text
        self.oldNumber = oldNumber
        self.newNumber = newNumber
    }

    /// Changes above it do not make it another line, but other numbers do.
    fileprivate func isSame(as other: DiffLine) -> Bool {
        kind == other.kind && text == other.text && oldNumber == other.oldNumber
            && newNumber == other.newNumber
    }
}

/// Lines that belong together.
public struct DiffPart: Identifiable, Equatable, Sendable {
    public let id: Int
    public let heading: String?
    public let lines: [DiffLine]

    public static func parts(of change: TextChange) -> [DiffPart] {
        var count = 0
        return change.hunks.enumerated().map { index, hunk in
            var (old, new) = (Int(hunk.oldStart), Int(hunk.newStart))
            let lines = hunk.lines.map { line in
                defer {
                    count += 1
                    if line.kind != .added { old += 1 }
                    if line.kind != .removed { new += 1 }
                }
                return DiffLine(
                    id: count, hunk: index, kind: line.kind, text: line.text,
                    oldNumber: line.kind == .added ? nil : old,
                    newNumber: line.kind == .removed ? nil : new)
            }
            return DiffPart(id: index, heading: hunk.heading, lines: lines)
        }
    }
}

/// What the user says about some lines. It is only on this Mac until it is sent.
public struct LineComment: Identifiable, Equatable, Sendable {
    public let id: UUID
    public let path: String
    public let lines: [DiffLine]
    public var text: String

    public init(id: UUID = UUID(), path: String, lines: [DiffLine], text: String = "") {
        self.id = id
        self.path = path
        self.lines = lines
        self.text = text
    }

    /// Such as `lines 4 to 6`. Lines that are gone have a number only in the old file.
    public var place: String {
        let new = lines.compactMap(\.newNumber)
        if let first = new.first, let last = new.last { return Self.name(first, last) }
        let old = lines.compactMap(\.oldNumber)
        guard let first = old.first, let last = old.last else { return "" }
        return "removed " + Self.name(first, last)
    }

    private static func name(_ first: Int, _ last: Int) -> String {
        first == last ? "line \(first)" : "lines \(first) to \(last)"
    }

    /// An ordinary message for the agent, with the lines, because their numbers can have
    /// changed by the time it reads this.
    public static func message(_ comments: [LineComment], about name: String) -> String {
        let parts = comments.map { comment in
            var code = comment.lines.prefix(mostQuotedLines).map { line in
                switch line.kind {
                case .unchanged: " " + line.text
                case .added: "+" + line.text
                case .removed: "-" + line.text
                }
            }
            if comment.lines.count > mostQuotedLines { code.append(" …") }
            let quote = code.joined(separator: "\n")
            var fence = "```"
            while quote.contains(fence) { fence += "`" }
            return """
                `\(comment.path)`, \(comment.place):
                \(fence)diff
                \(quote)
                \(fence)
                \(comment.text)
                """
        }
        return (["My comments on \(name):"] + parts).joined(separator: "\n\n")
    }

    private static let mostQuotedLines = 20
}

/// The changes in one worktree or pull request, and the user's comments that are not sent yet.
@MainActor @Observable
public final class CodeChanges {
    public enum Content: Equatable, Sendable {
        case loading
        case parts([DiffPart])
        /// Something to say instead of lines.
        case note(String)
    }

    public let source: ChangesSource
    @ObservationIgnored public var session: ServerSession

    /// Nil until they have been read.
    public private(set) var files: [ChangedFile]?
    public private(set) var hasMore = false
    public private(set) var failure: String?
    /// The files that show their lines.
    public private(set) var open: Set<String> = []
    private var contents: [String: Content] = [:]
    public private(set) var comments: [LineComment] = []
    /// The one that is being written.
    public var draft: LineComment?
    /// The comment that the draft changes, as it was before.
    @ObservationIgnored private var original: LineComment?

    /// An answer to an older question does not replace a newer one.
    @ObservationIgnored private var round = 0

    public init(source: ChangesSource, session: ServerSession) {
        self.source = source
        self.session = session
    }

    // MARK: Reading

    /// Reads the list and the open files again. What is on screen stays until then.
    public func reload() async {
        round += 1
        let mine = round
        let outcome = await session.ask(
            .changedFiles(ChangedFilesQuery(place: source.place)))
        guard mine == round else { return }
        switch outcome {
        case .changedFiles(let found):
            let isFirst = files == nil
            files = found.files
            hasMore = found.hasMore
            failure = nil
            let paths = Set(found.files.map(\.path))
            open.formIntersection(paths)
            contents = contents.filter { open.contains($0.key) }
            if isFirst, open.isEmpty, let first = found.files.first { open = [first.path] }
        case .failed(let failure):
            self.failure = failure.message
            return
        default: return
        }
        for path in open.sorted() {
            await load(path)
            guard mine == round else { return }
        }
    }

    public func toggle(_ path: String) async {
        if open.remove(path) == nil {
            open.insert(path)
            await load(path)
        }
    }

    public func content(of path: String) -> Content { contents[path] ?? .loading }

    private func load(_ path: String) async {
        let mine = round
        let outcome = await session.ask(
            .fileChange(FileChangeQuery(place: source.place, path: path)))
        guard mine == round, open.contains(path) else { return }
        switch outcome {
        case .fileChange(let change): contents[path] = Self.content(change)
        case .failed(let failure): contents[path] = .note(failure.message)
        default: break
        }
    }

    private static func content(_ change: FileChange) -> Content {
        switch change.content {
        case .text(let text) where text.hunks.isEmpty:
            .note(
                change.file.oldPath == nil
                    ? "No lines changed, only the file itself, such as its permissions."
                    : "Only its name changed.")
        case .text(let text): .parts(DiffPart.parts(of: text))
        case .binary: .note("This file is not text, so its changes cannot be shown.")
        case .tooLarge: .note("This change is too large to show here.")
        }
    }

    // MARK: Comments

    /// Starts a comment on a line, or takes in the lines up to this one.
    public func comment(on line: DiffLine, in path: String, extends: Bool = false) {
        if extends, let draft, draft.path == path, let first = draft.lines.first,
            case .parts(let parts) = content(of: path)
        {
            let lines = parts.first { $0.id == line.hunk }?.lines ?? []
            if let start = lines.firstIndex(where: { $0.isSame(as: first) }),
                let end = lines.firstIndex(of: line)
            {
                self.draft = LineComment(
                    id: draft.id, path: path,
                    lines: Array(lines[min(start, end)...max(start, end)]), text: draft.text)
                return
            }
        }
        // What was typed for other lines is not lost.
        finishDraft()
        draft = LineComment(path: path, lines: [line])
    }

    /// Adds what was written to the comments. Without text, there is nothing to add.
    public func finishDraft() {
        guard var done = draft else { return }
        done.text = done.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !done.text.isEmpty else { return cancelDraft() }
        (draft, original) = (nil, nil)
        comments.append(done)
    }

    /// A comment that was there before stays as it was.
    public func cancelDraft() {
        if let original { comments.append(original) }
        (draft, original) = (nil, nil)
    }

    public func edit(_ comment: LineComment) {
        finishDraft()
        comments.removeAll { $0.id == comment.id }
        (draft, original) = (comment, comment)
    }

    public func remove(_ comment: LineComment) {
        comments.removeAll { $0.id == comment.id }
    }

    /// The line that a comment is shown below, if all its lines are on screen and still the same.
    public func line(for comment: LineComment) -> DiffLine? {
        guard let last = comment.lines.last, open.contains(comment.path),
            case .parts(let parts) = content(of: comment.path)
        else { return nil }
        for part in parts {
            guard let end = part.lines.firstIndex(where: { $0.isSame(as: last) }) else { continue }
            let now = part.lines[...end].suffix(comment.lines.count)
            let isUnchanged =
                now.count == comment.lines.count
                && zip(now, comment.lines).allSatisfy { $0.isSame(as: $1) }
            return isUnchanged ? part.lines[end] : nil
        }
        return nil
    }

    /// Sends all comments as one message.
    public func send(to chatId: ChatId, about name: String) {
        finishDraft()
        guard !comments.isEmpty else { return }
        session.sendMessage(LineComment.message(comments, about: name), to: chatId)
        comments = []
    }
}
