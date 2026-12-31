import Foundation
import Observation
import SkipperProtocol

/// Something the command palette can do or go to.
public struct PaletteEntry: Sendable, Equatable, Identifiable {
    public enum Target: Hashable, Sendable {
        /// One of the app's actions, by its name in the code.
        case action(String)
        case setting(String)
        case server(UUID)
        case project(ProjectId)
        case task(TaskId)
        case chat(ChatId)
        case pullRequest(PullRequestId)
        case merge(PullRequestId)
        case webPage(WebPageId)
        case message(ChatId, ItemId, position: UInt64)
        /// Sends the text to the project's chat.
        case send(String, to: ChatId)
        case newTask(String, in: ProjectId)
    }

    public let target: Target
    public let title: String
    /// Where it is, or what kind of thing.
    public let detail: String
    /// Other words to find it by.
    public let keywords: [String]
    public let isArchived: Bool
    public let updatedAt: Timestamp

    public init(
        _ target: Target, title: String, detail: String = "", keywords: [String] = [],
        isArchived: Bool = false, updatedAt: Timestamp = 0
    ) {
        self.target = target
        self.title = title
        self.detail = detail
        self.keywords = keywords
        self.isArchived = isArchived
        self.updatedAt = updatedAt
    }

    public var id: Target { target }
}

/// An entry that fits what was typed.
public struct PaletteHit: Sendable, Equatable, Identifiable {
    public let entry: PaletteEntry
    /// The title in pieces, of which some were searched for.
    public let title: [SearchText]
    /// What was said, for a message.
    public let excerpt: [SearchText]?

    public var id: PaletteEntry.Target { entry.id }

    init(_ entry: PaletteEntry, characters: Set<Int> = [], excerpt: [SearchText]? = nil) {
        self.entry = entry
        self.excerpt = excerpt
        var pieces: [(text: String, matches: Bool)] = []
        for (index, character) in entry.title.enumerated() {
            let matches = characters.contains(index)
            if pieces.last?.matches == matches {
                pieces[pieces.count - 1].text.append(character)
            } else {
                pieces.append((String(character), matches))
            }
        }
        title = pieces.map { SearchText(text: $0.text, matches: $0.matches) }
    }
}

/// Entries that are prepared for searching.
struct PaletteIndex: Sendable {
    private struct Prepared: Sendable {
        let entry: PaletteEntry
        let title: SearchableText
        let keywords: [SearchableText]
    }

    private let prepared: [Prepared]

    init(_ entries: [PaletteEntry]) {
        prepared = entries.map { entry in
            Prepared(
                entry: entry, title: SearchableText(entry.title),
                keywords: entry.keywords.map(SearchableText.init))
        }
    }

    /// The best first.
    func search(_ text: String, limit: Int = 30) -> [PaletteHit] {
        let query = SearchableText(text)
        var found: [(score: Double, entry: PaletteEntry, characters: Set<Int>)] = []
        for one in prepared {
            guard let match = one.title.match(query, or: one.keywords) else { continue }
            let score = match.score - (one.entry.isArchived ? 15 : 0)
            found.append((score, one.entry, match.characters))
        }
        // Next to something that fits well, what only looks alike is noise.
        let best = found.map(\.score).max() ?? 0
        let least = best >= 80 ? 65.0 : 0
        return found.filter { $0.score >= least }
            .sorted { ($0.score, $0.entry.updatedAt) > ($1.score, $1.entry.updatedAt) }
            .prefix(limit).map { PaletteHit($0.entry, characters: $0.characters) }
    }
}

extension Overview {
    /// Everything on the server that has a name, the newest first.
    public var paletteEntries: [PaletteEntry] {
        var entries: [PaletteEntry] = []
        func key(_ id: TicketId?) -> [String] { id.flatMap { tickets[$0]?.key }.map { [$0] } ?? [] }
        for project in projects.values {
            entries.append(
                PaletteEntry(
                    .project(project.id), title: project.name, detail: ProjectWord.capitalOne,
                    keywords: [ProjectWord.capitalOne] + ProjectWord.alsoCalled
                        + key(project.ticketId), isArchived: project.archived,
                    updatedAt: project.updatedAt))
        }
        for task in tasks.values {
            let project = projects[task.projectId]
            entries.append(
                PaletteEntry(
                    .task(task.id), title: task.title, detail: project?.name ?? "Task",
                    keywords: ["Task", project?.name ?? ""] + key(task.ticketId),
                    isArchived: project?.archived ?? false || task.closed != nil,
                    updatedAt: task.updatedAt))
        }
        for chat in chats.values {
            let project = project(of: chat)
            // The project and the task are listed already.
            if project?.chatId == chat.id { continue }
            if let task = chat.taskId.flatMap({ tasks[$0] }), chats(of: task.id).first?.id == chat.id {
                continue
            }
            entries.append(
                PaletteEntry(
                    .chat(chat.id), title: chat.name, detail: project?.name ?? "Chat",
                    keywords: ["Chat", project?.name ?? ""], isArchived: chat.archived,
                    updatedAt: chat.updatedAt))
        }
        for pullRequest in pullRequests.values {
            guard let details = pullRequest.details else { continue }
            let name = "#\(pullRequest.number) \(details.title)"
            entries.append(
                PaletteEntry(
                    .pullRequest(pullRequest.id), title: name, detail: pullRequest.repository.name,
                    keywords: ["Pull Request", "PR", "GitHub", pullRequest.repository.name],
                    isArchived: details.state != .open, updatedAt: pullRequest.updatedAt))
            if pullRequest.isReady {
                entries.append(
                    PaletteEntry(
                        .merge(pullRequest.id), title: "Merge \(name)…",
                        detail: pullRequest.repository.name, keywords: ["Pull Request", "PR"],
                        updatedAt: pullRequest.updatedAt))
            }
        }
        return entries.sorted {
            ($0.updatedAt, "\($0.target)") > ($1.updatedAt, "\($1.target)")
        }
    }
}

extension SearchText {
    /// Without the signs that make text bold or code, which mean nothing in a short excerpt.
    var withoutMarkup: SearchText {
        SearchText(
            text: text.replacing("**", with: "").replacing("`", with: ""), matches: matches)
    }
}

extension ServerSession {
    /// Looks for what was said in any chat.
    func searchMessages(_ text: String) async -> Result<[PaletteHit], SearchFailure> {
        switch await ask(.search(SearchQuery(text: text, limit: 50))) {
        case .searchResults(let found):
            return .success(
                found.results.compactMap { result in
                    // The titles are here already, and the app finds them despite typos.
                    guard case .message(let message) = result.target,
                        let chat = overview.chats[message.chatId]
                    else { return nil }
                    return PaletteHit(
                        PaletteEntry(
                            .message(message.chatId, message.itemId, position: message.position),
                            title: overview.name(of: chat), isArchived: chat.archived,
                            updatedAt: result.updatedAt),
                        excerpt: result.excerpt?.map(\.withoutMarkup))
                })
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .success([])
        }
    }
}

extension ServerSession {
    /// Loads older messages until one at `position` would be there. Returns whether it is.
    public func load(back position: UInt64, in chatId: ChatId) async -> Bool {
        let holder = timeline(for: chatId)
        open(chatId)
        while !Task.isCancelled, holder.failure == nil {
            if let timeline = holder.timeline, !holder.isLoading {
                let isFarEnough = timeline.items.first.map { $0.position <= position } ?? false
                if !timeline.hasMore || isFarEnough {
                    return timeline.items.contains { $0.position == position }
                }
                loadOlder(chatId)
                // Nothing loads without a connection.
                if !holder.isLoading { return false }
            }
            try? await Task.sleep(for: .milliseconds(20))
        }
        return false
    }
}

/// What the open command palette shows.
@MainActor @Observable
public final class Palette {
    /// Shows without anything typed.
    private static let recent = 6
    private static let mostMessages = 8

    public var text = "" {
        didSet { if text != oldValue { search() } }
    }
    public private(set) var hits: [PaletteHit] = []
    public private(set) var messages: [PaletteHit] = []
    /// What can be done with the text itself.
    public private(set) var uses: [PaletteHit] = []
    /// The messages of the server are not there yet.
    public private(set) var isSearching = false
    public private(set) var failure: String?
    public var selection: PaletteEntry.Target?

    @ObservationIgnored private let commands: [PaletteEntry]
    @ObservationIgnored private let things: [PaletteEntry]
    @ObservationIgnored private let index: PaletteIndex
    @ObservationIgnored private let session: ServerSession?
    @ObservationIgnored private let project: Project?
    @ObservationIgnored private let pause: Duration
    @ObservationIgnored private var asking: Task<Void, Never>?

    /// - Parameters:
    ///   - commands: The app's actions, settings and servers, as they are now.
    ///   - project: Gets the text that matches nothing.
    ///   - pause: How long to wait for more letters before asking the server.
    public init(
        commands: [PaletteEntry], session: ServerSession?, project: Project?,
        pause: Duration = .milliseconds(150)
    ) {
        self.commands = commands
        self.session = session
        self.project = project
        self.pause = pause
        things = session.map { $0.overview.paletteEntries + $0.webPageEntries } ?? []
        index = PaletteIndex(commands + things)
        search()
    }

    /// Everything in the order it is shown.
    public var all: [PaletteHit] { hits + messages + uses }

    public var selected: PaletteHit? { all.first { $0.id == selection } }

    /// Moves down, or up with a negative number, and goes around at the ends.
    public func move(by steps: Int) {
        let all = all
        guard !all.isEmpty else { return }
        let index = all.firstIndex { $0.id == selection }
        let next = index.map { $0 + steps } ?? (steps > 0 ? 0 : -1)
        selection = all[(next % all.count + all.count) % all.count].id
    }

    /// Stops asking the server.
    public func close() {
        asking?.cancel()
    }

    private func search() {
        asking?.cancel()
        isSearching = false
        failure = nil
        messages = []
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else {
            uses = []
            let recent = things.lazy.filter { !$0.isArchived }.prefix(Self.recent)
            hits = (Array(recent) + commands).map { PaletteHit($0) }
            selection = hits.first?.id
            return
        }
        hits = index.search(text)
        uses = uses(of: text)
        selection = hits.first?.id
        // One letter is in nearly every message.
        guard let session, session.status == .online, text.count > 1 else { return settle() }
        isSearching = true
        asking = Task { [pause] in
            try? await Task.sleep(for: pause)
            if Task.isCancelled { return }
            let found = await session.searchMessages(text)
            if Task.isCancelled { return }
            isSearching = false
            switch found {
            case .success(let found): messages = Array(found.prefix(Self.mostMessages))
            case .failure(let why): failure = why.message
            }
            settle()
        }
    }

    /// Text goes to an agent only when it is clear that nothing else was found.
    private func settle() {
        if selection == nil { selection = all.first?.id }
    }

    private func uses(of text: String) -> [PaletteHit] {
        guard let project, session?.status == .online else { return [] }
        return [
            PaletteEntry(
                .send(text, to: project.chatId), title: "Send “\(text)”",
                detail: "To the chat of \(project.name)"),
            PaletteEntry(
                .newTask(text, in: project.id), title: "Create task “\(text)”",
                detail: "In \(project.name)"),
        ].map { PaletteHit($0) }
    }
}
