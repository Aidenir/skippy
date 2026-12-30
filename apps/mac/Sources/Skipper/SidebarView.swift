import SkipperCore
import SkipperProtocol
import SwiftUI

/// The left sidebar: which server, what needs an answer, the chats and the plan limits.
struct SidebarView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ServerSwitcher(session: session)
            VStack(spacing: 1) {
                RowButton(action: { AppAction.newChat.run(in: model) }) {
                    symbol("plus")
                    Text("New chat")
                }
                .disabled(!AppAction.newChat.isEnabled(in: model))
                RowButton(
                    isSelected: model.destination == .needsYou,
                    action: { model.destination = .needsYou }
                ) {
                    symbol("tray")
                    Text("Needs you")
                    Spacer()
                    if !session.overview.openRequests.isEmpty {
                        Text("\(session.overview.openRequests.count)")
                            .font(.system(size: 12, weight: .semibold))
                    }
                }
            }
            chats
            if !session.extras.usage.isEmpty { UsageMeters(usage: session.extras.usage) }
        }
        .font(.system(size: 13))
        .padding(.horizontal, 12)
        .padding(.vertical, 14)
        .background(Theme.sidebar)
    }

    private var chats: some View {
        let all = session.overview.chatsByActivity
        let pinned = all.filter { model.preferences.pinned.contains($0.id) }
        let active = all.filter {
            !model.preferences.pinned.contains($0.id) && $0.isActive(now: .now)
        }
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                section("Pinned", pinned)
                section("Active", active)
                RowButton(
                    isSelected: model.destination == .allChats,
                    action: { model.destination = .allChats }
                ) {
                    symbol("bubble.left")
                    Text("All chats")
                    Spacer()
                    Text("\(session.overview.chats.count)").font(.system(size: 12))
                }
                .foregroundStyle(Theme.muted)
            }
        }
        .scrollIndicators(.automatic)
        .frame(maxHeight: .infinity)
    }

    @ViewBuilder private func section(_ title: String, _ chats: [Chat]) -> some View {
        if !chats.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                Text(title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Theme.muted)
                    .accessibilityAddTraits(.isHeader)
                VStack(spacing: 1) {
                    ForEach(chats, id: \.id) { ChatRow(chat: $0) }
                }
            }
        }
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name).foregroundStyle(Theme.muted).frame(width: 16)
    }
}

private struct ChatRow: View {
    let chat: Chat
    @Environment(AppModel.self) private var model

    private var isSelected: Bool { model.destination == .chat(chat.id) }

    var body: some View {
        RowButton(isSelected: isSelected, action: { model.destination = .chat(chat.id) }) {
            Text(chat.title)
                .fontWeight(isSelected ? .semibold : .regular)
                .lineLimit(1)
            Spacer(minLength: 0)
            if let mark = StatusMark(chat.status) { StatusIcon(mark: mark) }
        }
        .contextMenu {
            Button(model.preferences.pinned.contains(chat.id) ? "Unpin" : "Pin") {
                model.preferences.togglePin(chat.id)
            }
            Button("Rename…") { model.sheet = .rename(chat) }
        }
    }
}

private struct ServerSwitcher: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var isOpen = false

    var body: some View {
        RowButton(action: { isOpen.toggle() }) {
            Text(session.server.name).font(.system(size: 14, weight: .semibold)).lineLimit(1)
            Text(place(of: session.server))
                .font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(1)
            Spacer(minLength: 0)
            Image(systemName: "chevron.down")
                .font(.system(size: 10, weight: .semibold)).foregroundStyle(Theme.muted)
        }
        .accessibilityLabel("Switch server")
        .accessibilityValue(session.server.name)
        .popover(isPresented: $isOpen, arrowEdge: .bottom) { list }
        .padding(.bottom, 8)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(model.sessions, id: \.server.id) { other in
                RowButton(action: { choose(other) }) { row(other) }
            }
            Divider().padding(.vertical, 4)
            RowButton(action: {
                isOpen = false
                AppAction.addServer.run(in: model)
            }) {
                Image(systemName: "plus").foregroundStyle(Theme.muted).frame(width: 16)
                Text("Add a server")
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(Theme.text)
        .padding(6)
        .frame(width: 290)
    }

    private func choose(_ other: ServerSession) {
        isOpen = false
        model.select(other.server)
    }

    @ViewBuilder private func row(_ other: ServerSession) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(other.server.name).fontWeight(.semibold)
            Text(place(of: other.server)).font(.system(size: 12)).foregroundStyle(Theme.muted)
        }
        .padding(.vertical, 6)
        Spacer()
        Text(state(of: other)).font(.system(size: 12)).foregroundStyle(Theme.muted)
        Image(systemName: "checkmark")
            .foregroundStyle(Theme.muted)
            .opacity(other === session ? 1 : 0)
            .accessibilityHidden(other !== session)
    }

    private func place(of server: SavedServer) -> String {
        server.isLocal ? "This Mac" : server.address
    }

    private func state(of session: ServerSession) -> String {
        switch session.status {
        case .online:
            switch session.overview.openRequests.count {
            case 0: ""
            case 1: "1 needs you"
            case let count: "\(count) need you"
            }
        case .connecting: "Connecting"
        case .offline, .stopped: "Offline"
        }
    }
}
