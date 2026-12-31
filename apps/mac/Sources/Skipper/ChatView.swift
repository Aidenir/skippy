import SkipperCore
import SkipperProtocol
import SwiftUI

/// The chat, with its tasks in a slim sidebar.
struct ChatView: View {
    let session: ServerSession
    let chat: Chat
    @Environment(AppModel.self) private var model

    /// In a panel narrower than this, the messages need all of it.
    private static let roomForBoth = 660.0

    var body: some View {
        GeometryReader { space in
            HStack(spacing: 0) {
                let holder = session.timeline(for: chat.id)
                let sidebar = ChatSidebar(
                    session: session, chat: chat, timeline: holder.timeline,
                    terminals: model.hiddenTerminals(of: chat))
                let hasRoom = space.size.width >= Self.roomForBoth
                let showsSidebar =
                    model.allowsDetails
                    && (model.openedDetails.contains(chat.id) || sidebar.hasContent && hasRoom)
                VStack(spacing: 0) {
                    MessagesView(session: session, chat: chat, holder: holder)
                    let pages = session.overview.webPages(beside: chat)
                    if !showsSidebar, !pages.isEmpty {
                        WebPageLine(pages: pages, session: session)
                            .frame(maxWidth: 860)
                            .padding(.horizontal, 24)
                    }
                    ComposerView(session: session, chat: chat)
                        .frame(maxWidth: 860)
                        .padding(.horizontal, 20)
                        .padding(.bottom, 18)
                }
                .frame(maxWidth: .infinity)
                .overlay(alignment: .trailing) {
                    // Asked for in a narrow panel, where it lies over the messages.
                    if showsSidebar, !hasRoom {
                        sidebar.frame(width: min(300, space.size.width))
                            .overlay(alignment: .leading) {
                                Rectangle().fill(Theme.line).frame(width: 1)
                            }
                    }
                }
                .onChange(of: showsSidebar, initial: true) {
                    if showsSidebar {
                        model.detailsOnScreen = chat.id
                    } else if model.detailsOnScreen == chat.id {
                        model.detailsOnScreen = nil
                    }
                }
                .onChange(of: hasRoom) {
                    // It must not cover the messages only because the panel became narrower.
                    if !hasRoom { model.openedDetails.remove(chat.id) }
                }
                if showsSidebar, hasRoom {
                    Rectangle().fill(Theme.line).frame(width: 1)
                    sidebar.frame(width: 300)
                }
            }
            .frame(width: space.size.width, height: space.size.height)
        }
        .onAppear { session.open(chat.id) }
    }
}

private struct ScrollPlace: Equatable {
    let size: CGSize
    let content: CGSize
    let top: Double
    /// How much there is below what is on screen.
    let below: Double
}

private struct MessagesView: View {
    let session: ServerSession
    let chat: Chat
    let holder: ChatTimeline

    @Environment(AppModel.self) private var model
    @State private var openFolds: Set<ItemId> = []

    @State private var isAtEnd = true
    @State private var resizedAt = Date.now

    private static let contentId = "messages"

    var body: some View {
        ScrollViewReader { scroll in
            messages.environment(\.openFolds, openFolds)
                .onScrollGeometryChange(for: ScrollPlace.self) {
                    ScrollPlace(
                        size: $0.containerSize, content: $0.contentSize, top: $0.visibleRect.minY,
                        below: $0.contentSize.height - $0.visibleRect.maxY)
                } action: { old, new in
                    if follow(old, new) { scroll.scrollTo(Self.contentId, anchor: .bottom) }
                }
                .task(id: model.revealed) {
                guard let revealed = model.revealed, revealed.chatId == chat.id else { return }
                let isLoaded = await session.load(back: revealed.position, in: chat.id)
                openFolds = Set(holder.timeline?.parents(of: revealed.itemId) ?? [])
                defer { openFolds = [] }
                // The new rows need a moment to get their places.
                try? await Task.sleep(for: .milliseconds(100))
                if Task.isCancelled { return }
                if isLoaded { scroll.scrollTo(revealed.itemId, anchor: .center) }
                model.revealed = nil
            }
        }
    }

    /// Whether to go back to the end, because a new size pushed it off the screen. The last
    /// message can hold a question, whose buttons have to stay in sight when a panel opens. The
    /// text gets its new places in several steps, so this goes on for a moment.
    private func follow(_ old: ScrollPlace, _ new: ScrollPlace) -> Bool {
        if old.size != new.size { resizedAt = .now }
        if new.below < 4 {
            isAtEnd = true
            return false
        }
        let isNewLayout = old.size != new.size || old.content != new.content
        // Otherwise the user scrolled, or opened something.
        if isNewLayout, isAtEnd, resizedAt.timeIntervalSinceNow > -1 { return true }
        if isNewLayout || new.top < old.top { isAtEnd = false }
        return false
    }

    private var messages: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                loading
                ForEach(holder.timeline?.rows ?? []) { row in
                    TimelineRowView(row: row).equatable()
                }
                ForEach(undecided, id: \.id) { TrustCard(repository: $0) }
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
            .id(Self.contentId)
        }
        .defaultScrollAnchor(.bottom)
        .defaultScrollAnchor(.top, for: .alignment)
    }

    /// Repositories that keep this chat's agent from starting.
    private var undecided: [Repository] {
        guard let project = session.overview.project(of: chat) else { return [] }
        return session.overview.repositories(of: project).filter { $0.trust == .undecided }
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

private struct OutgoingView: View {
    let message: OutgoingMessage
    let session: ServerSession

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            AttachmentsView(attachments: message.attachments)
            if !message.text.isEmpty { Bubble(text: message.text).opacity(0.6) }
            if let failure = message.failure {
                HStack(spacing: 10) {
                    Text("Not sent. \(failure)").foregroundStyle(Theme.red)
                    Button("Try again") {
                        session.discard(message)
                        session.sendMessage(
                            message.text, attachments: message.attachments, to: message.chatId)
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
