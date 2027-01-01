import Foundation
import SkipperCore
import SkipperProtocol

/// What the user has chosen for a project or quick chat that does not exist yet.
struct NewWork {
    enum Kind: CaseIterable {
        case project, chat

        var title: String {
            switch self {
            case .project: ProjectWord.capitalOne
            case .chat: "Quick chat"
            }
        }

        var heading: String {
            switch self {
            case .project: "New \(ProjectWord.one)"
            case .chat: "New chat"
            }
        }
    }

    enum Place: Hashable {
        case folder(String)
        /// Only for projects.
        case nowhere
    }

    var kind = Kind.project
    /// Missing until the user picks another than the usual one.
    var agentId: AgentId?
    /// Missing until the user picks something else than the agent's defaults.
    var settings: ChatSettings?
    /// Missing until the user picks something else than the usual start folder.
    var place: Place?
    /// Only for projects.
    var ticket: Ticket?
    var isStarting = false
    var failure: String?

    /// Where it starts. Nil when the user has to choose first.
    func place(with settings: ServerSettings) -> Place? {
        if kind == .project, !settings.projectsHaveStartFolders { return .nowhere }
        if let place, place != .nowhere || kind == .project { return place }
        if let usual = settings.foldersToStartIn.first { return .folder(usual) }
        return kind == .project ? .nowhere : nil
    }

    /// A ticket alone would leave the project's agent with nothing to do.
    func firstMessage(_ draft: Draft) -> String {
        guard kind == .project, let ticket, draft.message.isEmpty else { return draft.message }
        return "Start on \(ticket.key)."
    }

    func canStart(with draft: Draft, settings: ServerSettings) -> Bool {
        guard !isStarting, place(with: settings) != nil else { return false }
        if draft.canBeSent { return true }
        return kind == .project && ticket != nil && draft.message.isEmpty
            && draft.attachments.isEmpty
    }
}

extension AppModel {
    /// Names the draft of new work, which has no chat yet.
    func newWorkId(on session: ServerSession) -> String { "new-\(session.server.id.uuidString)" }

    func work(on session: ServerSession) -> NewWork { newWork[session.server.id] ?? NewWork() }

    func changeWork(on session: ServerSession, _ change: (inout NewWork) -> Void) {
        change(&newWork[session.server.id, default: NewWork()])
    }

    /// Nothing is made on the server until the first message, so leaving it leaves nothing behind.
    func openNewWork(_ kind: NewWork.Kind) {
        guard let session else { return }
        changeWork(on: session) { $0.kind = kind }
        destination = .newWork
    }

    func agentId(for work: NewWork, on session: ServerSession) -> AgentId {
        work.agentId ?? session.defaultAgentId ?? ""
    }

    func canStartWork(on session: ServerSession) -> Bool {
        let work = work(on: session)
        let draft = drafts[newWorkId(on: session)] ?? Draft()
        return session.status == .online && !agentId(for: work, on: session).isEmpty
            && work.canStart(with: draft, settings: session.overview.settings)
    }

    /// Makes the project or chat, and sends what is written as its first message.
    func startWork(on session: ServerSession) async {
        guard canStartWork(on: session) else { return }
        let work = work(on: session)
        let id = newWorkId(on: session)
        let draft = drafts.removeValue(forKey: id) ?? Draft()
        changeWork(on: session) {
            $0.isStarting = true
            $0.failure = nil
        }
        switch await create(work, draft, on: session) {
        case .success(let chatId):
            session.sendMessage(
                work.firstMessage(draft), attachments: draft.attachments.map(\.attachment),
                to: chatId)
            newWork[session.server.id] = NewWork()
            leaveNewWork(for: chatId, on: session)
        case .failure(let problem):
            drafts[id, default: Draft()].putBack(draft)
            changeWork(on: session) {
                $0.isStarting = false
                $0.failure = problem.message
            }
        }
    }

    private func create(
        _ work: NewWork, _ draft: Draft, on session: ServerSession
    ) async -> Result<ChatId, SearchFailure> {
        let agentId = agentId(for: work, on: session)
        var folder: String?
        if case .folder(let path) = work.place(with: session.overview.settings) { folder = path }
        let command: Command =
            switch work.kind {
            case .project:
                .createProject(
                    CreateProject(
                        title: nil, agentId: agentId, ticketId: work.ticket?.id,
                        repositoryFolders: draft.mentionedRepositories, startFolder: folder))
            case .chat:
                .createChat(
                    CreateChat(
                        agentId: agentId, folder: folder, title: nil, projectId: nil, taskId: nil,
                        settings: work.settings))
            }
        switch await session.perform(command) {
        case .chatCreated(let created): return .success(created.chatId)
        case .projectCreated(let created):
            // Before the message, so that the first answer already uses them.
            if let settings = work.settings {
                let edit = EditChatSettings(chatId: created.chatId, settings: settings)
                if case .failed(let failure) = await session.perform(.editChatSettings(edit)) {
                    alert = failure.message
                }
            }
            return .success(created.chatId)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .failure(SearchFailure(message: "The server did not say where it is."))
        }
    }
}
