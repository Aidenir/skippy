import SkipperCore
import SkipperProtocol
import SwiftUI

/// Every open question on this server, oldest first.
struct NeedsYouView: View {
    let session: ServerSession

    var body: some View {
        let requests = session.overview.requestsByAge
        ListPage(isEmpty: requests.isEmpty, emptyText: "Nothing needs you right now.") {
            ForEach(requests, id: \.id) { RequestCard(request: $0, showsChat: true) }
        }
    }
}

struct AllChatsView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var search = ""

    private var chats: [Chat] {
        session.overview.chats.values
            .filter { search.isEmpty || $0.title.localizedStandardContains(search) }
            .sorted { $0.updatedAt > $1.updatedAt }
    }

    var body: some View {
        VStack(spacing: 0) {
            TextField("Search chats", text: $search)
                .textFieldStyle(.plain)
                .font(.system(size: 14))
                .padding(.horizontal, 12)
                .frame(maxWidth: 812)
                .frame(height: 36)
                .background(Theme.card, in: .rect(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.strongLine))
                .padding(.horizontal, 24)
                .padding(.top, 20)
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
            Text(chat.title).lineLimit(1)
            Text(chat.folder).foregroundStyle(Theme.muted).lineLimit(1).truncationMode(.head)
            Spacer()
            Text(chat.archived ? "Archived" : chat.updatedAt.date.formatted(.relative(presentation: .named)))
                .foregroundStyle(Theme.muted)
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

private struct ListPage<Content: View>: View {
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
