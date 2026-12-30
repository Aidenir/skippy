import SkipperCore
import SkipperProtocol
import SwiftUI

struct MainView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        Group {
            if model.pairing != nil {
                PairingView()
            } else if let session = model.session {
                workspace(session)
            } else {
                Theme.panel
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.backdrop)
        .foregroundStyle(Theme.text)
        .tint(Theme.blue)
        .navigationTitle(title)
        .toolbar { toolbar }
        .toolbarBackground(Theme.sidebar, for: .windowToolbar)
        .toolbarBackgroundVisibility(.visible, for: .windowToolbar)
        .sheet(item: $model.sheet) { sheet in
            switch sheet {
            case .newChat: NewChatView()
            case .rename(let chat): RenameView(chat: chat)
            }
        }
        .confirmationDialog(
            model.confirmation?.title ?? "", isPresented: isPresented($model.confirmation),
            presenting: model.confirmation
        ) { confirmation in
            Button(confirmation.button, role: .destructive, action: confirmation.run)
        } message: {
            Text($0.message)
        }
        .alert(
            "That did not work", isPresented: isPresented($model.alert), presenting: model.alert
        ) { _ in
            Button("OK") {}
        } message: {
            Text($0)
        }
    }

    private func isPresented<Value>(_ value: Binding<Value?>) -> Binding<Bool> {
        Binding {
            value.wrappedValue != nil
        } set: {
            if !$0 { value.wrappedValue = nil }
        }
    }

    private var title: String {
        if model.pairing != nil { return "Skipper" }
        return switch model.destination {
        case .needsYou: "Needs you"
        case .allChats: "All chats"
        case .chat, nil: model.chat?.title ?? "Skipper"
        }
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if model.pairing == nil {
            ToolbarItem(placement: .navigation) {
                actionButton(.toggleSidebar, "sidebar.leading")
            }
            if model.chat != nil {
                ToolbarItem(placement: .primaryAction) {
                    actionButton(.toggleChatSidebar, "sidebar.trailing")
                }
            }
        }
    }

    private func actionButton(_ action: AppAction, _ symbol: String) -> some View {
        Button(action.title(in: model), systemImage: symbol) { action.run(in: model) }
            .help(action.title(in: model))
    }

    private func workspace(_ session: ServerSession) -> some View {
        HStack(spacing: 0) {
            if model.showsSidebar {
                SidebarView(session: session)
                    .frame(width: 268)
                Rectangle().fill(Theme.line).frame(width: 1)
            }
            VStack(spacing: 0) {
                ConnectionBanner(session: session)
                content(session)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .id(session.server.id)
    }

    @ViewBuilder private func content(_ session: ServerSession) -> some View {
        switch model.destination {
        case .needsYou: NeedsYouView(session: session)
        case .allChats: AllChatsView(session: session)
        case .chat, nil:
            if let chat = model.chat {
                PanelView(node: model.preferences.layout(for: chat.id), session: session, chat: chat)
                    .padding(8)
                    .id(chat.id)
                    .onAppear { model.keepDestination() }
            } else {
                emptyState(session)
            }
        }
    }

    @ViewBuilder private func emptyState(_ session: ServerSession) -> some View {
        if session.status == .online {
            VStack(spacing: 14) {
                Text("No chats yet").font(.system(size: 16, weight: .semibold))
                Text("Start one to give an agent some work.").foregroundStyle(Theme.muted)
                Button("New chat") { AppAction.newChat.run(in: model) }
                    .buttonStyle(PrimaryButton())
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Color.clear
        }
    }
}

/// Says so when what is on screen may be out of date.
private struct ConnectionBanner: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model

    var body: some View {
        switch session.status {
        case .online: EmptyView()
        case .connecting: banner("Connecting to \(session.server.name)…") { EmptyView() }
        case .offline(let reason):
            banner("\(reason) Trying again.") {
                Button("Try now") { session.retryNow() }
            }
        case .stopped(let reason):
            banner(reason) {
                Button("Pair again") { model.pairing = PairingDraft() }
            }
        }
    }

    private func banner(
        _ text: String, @ViewBuilder button: () -> some View
    ) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "bolt.horizontal.circle").foregroundStyle(Theme.muted)
            Text(text).font(.system(size: 13)).textSelection(.enabled)
            Spacer(minLength: 8)
            button().buttonStyle(SecondaryButton())
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 44)
        .background(Theme.card)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
    }
}
