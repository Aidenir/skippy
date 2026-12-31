import SkipperCore
import SkipperProtocol
import SwiftUI

/// Everything on this server that waits for the user.
struct NeedsYouView: View {
    let session: ServerSession

    var body: some View {
        let waiting = session.overview.needsYou
        ListPage(isEmpty: waiting.isEmpty, emptyText: "Nothing needs you right now.") {
            ForEach(waiting) { attention in
                switch attention {
                case .trust(let repository): TrustCard(repository: repository)
                case .request(let request): RequestCard(request: request, showsChat: true)
                case .decision(let decision): DecisionCard(decision: decision)
                case .merge(let pullRequest):
                    PullRequestCard(pullRequest: pullRequest, showsTask: true)
                case .kept(let worktree, let kept): KeptWorkCard(worktree: worktree, kept: kept)
                }
            }
        }
    }
}

struct AllProjectsView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var search = ""

    private var projects: [Project] {
        session.overview.projects.values
            .filter { search.isEmpty || $0.name.localizedStandardContains(search) }
            .sorted { $0.updatedAt > $1.updatedAt }
    }

    var body: some View {
        VStack(spacing: 0) {
            SearchField(prompt: "Search \(ProjectWord.many)", text: $search)
            ListPage(
                isEmpty: projects.isEmpty,
                emptyText: search.isEmpty ? "No \(ProjectWord.many) yet." : "No \(ProjectWord.one) has that name."
            ) {
                VStack(spacing: 2) {
                    ForEach(projects, id: \.id) { row($0) }
                }
            }
        }
    }

    private func row(_ project: Project) -> some View {
        let tasks = session.overview.tasks(in: project.id)
        let done = tasks.filter { $0.status == .done }.count
        return RowButton(action: { model.destination = .chat(project.chatId) }) {
            if let status = session.overview.status(of: project) {
                StatusIcon(mark: StatusMark(status))
            }
            Text(project.name).lineLimit(1)
            if !tasks.isEmpty {
                Text("\(done) of \(tasks.count) done").foregroundStyle(Theme.muted)
            }
            Spacer()
            Age(isArchived: project.archived, updatedAt: project.updatedAt)
        }
        .font(.system(size: 13))
        .contextMenu {
            if project.archived {
                Button("Bring back") { model.setArchived(project, false) }
            } else {
                Button("Archive…") { model.confirmArchive(project) }
            }
        }
    }
}

struct AllChatsView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var search = ""

    private var chats: [Chat] {
        session.overview.chats.values
            .filter {
                search.isEmpty
                    || session.overview.name(of: $0).localizedStandardContains(search)
            }
            .sorted { $0.updatedAt > $1.updatedAt }
    }

    var body: some View {
        VStack(spacing: 0) {
            SearchField(prompt: "Search chats", text: $search)
            ListPage(
                isEmpty: chats.isEmpty,
                emptyText: search.isEmpty ? "No chats yet." : "No chat has that name."
            ) {
                VStack(spacing: 2) {
                    ForEach(chats, id: \.id) { row($0) }
                }
            }
        }
    }

    private func row(_ chat: Chat) -> some View {
        RowButton(action: { model.destination = .chat(chat.id) }) {
            if let mark = StatusMark(chat.status) { StatusIcon(mark: mark) }
            Text(session.overview.name(of: chat)).lineLimit(1)
            // The folders of projects are Skipper's own, and say nothing to the user.
            Text(session.overview.project(of: chat)?.name ?? chat.folder)
                .foregroundStyle(Theme.muted).lineLimit(1).truncationMode(.head)
            Spacer()
            Age(isArchived: chat.archived, updatedAt: chat.updatedAt)
        }
        .font(.system(size: 13))
        .contextMenu {
            if chat.archived {
                Button("Bring back") {
                    model.perform(.archiveChat(ArchiveChat(chatId: chat.id, archived: false)))
                }
            }
        }
    }
}

private struct SearchField: View {
    let prompt: String
    @Binding var text: String

    var body: some View {
        TextField(prompt, text: $text)
            .textFieldStyle(.plain)
            .font(.system(size: 14))
            .padding(.horizontal, 12)
            .frame(maxWidth: 812)
            .frame(height: 36)
            .background(Theme.card, in: .rect(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.strongLine))
            .padding(.horizontal, 24)
            .padding(.top, 20)
    }
}

private struct Age: View {
    let isArchived: Bool
    let updatedAt: Timestamp

    var body: some View {
        Text(isArchived ? "Archived" : updatedAt.date.formatted(.relative(presentation: .named)))
            .foregroundStyle(Theme.muted)
    }
}

struct ListPage<Content: View>: View {
    let isEmpty: Bool
    let emptyText: String
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if isEmpty {
                    Text(emptyText)
                        .font(.system(size: 14)).foregroundStyle(Theme.muted)
                        .frame(maxWidth: .infinity).padding(.top, 80)
                } else {
                    content
                }
            }
            .padding(24)
            .frame(maxWidth: 860)
            .frame(maxWidth: .infinity)
        }
    }
}
