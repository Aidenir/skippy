import SkipperCore
import SkipperProtocol
import SwiftUI

/// The chat, with its tasks in a slim sidebar.
struct ChatView: View {
    let session: ServerSession
    let chat: Chat
    @Environment(AppModel.self) private var model

    var body: some View {
        let holder = session.timeline(for: chat.id)
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                MessagesView(session: session, chat: chat, holder: holder)
                ComposerView(session: session, chat: chat)
                    .frame(maxWidth: 860)
                    .padding(.horizontal, 20)
                    .padding(.bottom, 18)
            }
            .frame(maxWidth: .infinity)
            let sidebar = ChatSidebar(session: session, chat: chat, timeline: holder.timeline)
            if model.showsChatSidebar, sidebar.hasContent {
                Rectangle().fill(Theme.line).frame(width: 1)
                sidebar.frame(width: 300)
            }
        }
        .onAppear { session.open(chat.id) }
    }
}

private struct MessagesView: View {
    let session: ServerSession
    let chat: Chat
    let holder: ChatTimeline

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                loading
                ForEach(holder.timeline?.rows ?? []) { row in
                    TimelineRowView(row: row).equatable()
                }
                if let turn = session.overview.lastEnded[chat.id] { EndNotice(turn: turn) }
                ForEach(session.overview.requests(in: chat.id), id: \.id) { request in
                    RequestCard(request: request)
                }
                ForEach(session.outgoing.filter { $0.chatId == chat.id }) { message in
                    OutgoingView(message: message, session: session)
                }
                if chat.status == .working { WorkingLine(chat: chat, session: session) }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 20)
            .frame(maxWidth: 860)
            .frame(maxWidth: .infinity)
        }
        .defaultScrollAnchor(.bottom)
        .defaultScrollAnchor(.top, for: .alignment)
    }

    @ViewBuilder private var loading: some View {
        if let failure = holder.failure {
            Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
        } else if holder.isLoading {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity)
        } else if holder.timeline?.hasMore == true {
            Button("Show earlier messages") { session.loadOlder(chat.id) }
                .buttonStyle(SecondaryButton())
                .frame(maxWidth: .infinity)
        }
    }
}

private struct WorkingLine: View {
    let chat: Chat
    let session: ServerSession

    var body: some View {
        let name = session.agents.first { $0.id == chat.agentId }?.name ?? "The agent"
        HStack(spacing: 8) {
            Spinner(color: Theme.yellow).frame(width: 13, height: 13)
            Text("\(name) is working").font(.system(size: 13)).foregroundStyle(Theme.muted)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Says why a turn stopped early. A turn that finished needs no words.
private struct EndNotice: View {
    let turn: Turn

    var body: some View {
        if let text {
            Text(text).font(.system(size: 13)).foregroundStyle(Theme.muted)
        }
    }

    private var text: String? {
        guard let end = turn.end else { return nil }
        let reason: String? =
            switch end.reason {
            case .finished: nil
            case .interrupted: "You stopped the agent."
            case .maxTokens: "The agent stopped because its answer became too long."
            case .maxRequests: "The agent stopped because it took too many steps."
            case .refused: "The agent declined to go on."
            case .failed: "The agent ran into an error."
            case .agentLost: "The agent quit unexpectedly."
            }
        return [reason, end.message].compactMap(\.self).joined(separator: " ").nonEmpty
    }
}

extension String {
    fileprivate var nonEmpty: String? { isEmpty ? nil : self }
}

private struct OutgoingView: View {
    let message: OutgoingMessage
    let session: ServerSession

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            Bubble(text: message.text).opacity(0.6)
            if let failure = message.failure {
                HStack(spacing: 10) {
                    Text("Not sent. \(failure)").foregroundStyle(Theme.red)
                    Button("Try again") {
                        session.discard(message)
                        session.sendMessage(message.text, to: message.chatId)
                    }
                    Button("Discard") { session.discard(message) }
                }
                .buttonStyle(.link)
            } else {
                Text("Sending").foregroundStyle(Theme.muted)
            }
        }
        .font(.system(size: 12))
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}
