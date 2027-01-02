import SkipperCore
import SkipperProtocol
import SwiftUI

struct MainView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @Environment(\.openWindow) private var openWindow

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
        .overlay {
            if let palette = model.palette { PaletteView(palette: palette) }
        }
        .onChange(of: model.session?.server.id) { model.closePalette() }
        .background(Theme.backdrop)
        .foregroundStyle(Theme.text)
        .tint(Theme.blue)
        .navigationTitle(title)
        .navigationSubtitle(subtitle)
        .toolbar { toolbar }
        .toolbarBackground(Theme.sidebar, for: .windowToolbar)
        .toolbarBackgroundVisibility(.visible, for: .windowToolbar)
        .background(
            WindowReader { window in
                model.notifications.window = window
                model.notifications.openWindow = { openWindow(id: "main") }
            }
        )
        .onChange(of: model.wantsSettings) {
            guard model.wantsSettings else { return }
            model.wantsSettings = false
            openSettings()
        }
        .sheet(item: $model.sheet) { sheet in
            switch sheet {
            case .rename(let chat):
                RenameView(heading: "Rename chat", title: chat.title) {
                    model.perform(.renameChat(RenameChat(chatId: chat.id, title: $0)))
                }
            case .renameProject(let project):
                RenameView(heading: "Rename \(ProjectWord.one)", title: project.title) {
                    model.perform(
                        .editProject(
                            EditProject(
                                projectId: project.id, title: $0, agentId: nil, pinned: nil,
                                archived: nil, automaticFixes: nil)))
                }
            case .newTask(let project): TaskEditor(projectId: project.id, task: nil)
            case .editTask(let task): TaskEditor(projectId: task.projectId, task: task)
            case .editMessage(let item, let message):
                EditMessageView(item: item, message: message)
            case .renameServer(let server):
                RenameView(heading: "Rename server", title: server.name) { name in
                    if let session = model.sessions.first(where: { $0.server.id == server.id }) {
                        model.rename(session, to: name)
                    }
                }
            }
        }
        .confirming($model.confirmation)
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
        case .newWork: model.session.map { model.work(on: $0).kind.heading } ?? "Skipper"
        case .needsYou: "Needs you"
        case .allProjects: "All \(ProjectWord.many)"
        case .allChats: "All quick chats"
        case .tasks: model.project?.name ?? "Tasks"
        case .chat, nil: model.chat.flatMap { model.session?.overview.name(of: $0) } ?? "Skipper"
        }
    }

    /// The project a task's chat belongs to.
    private var subtitle: String {
        guard model.pairing == nil else { return "" }
        if case .tasks = model.destination { return "Tasks" }
        guard let chat = model.chat, chat.taskId != nil else { return "" }
        return model.session?.overview.project(of: chat)?.name ?? ""
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if model.pairing == nil {
            ToolbarItem(placement: .navigation) {
                actionButton(.toggleSidebar, "sidebar.leading")
            }
            // Always the same four in the same places, so that none moves when another is used.
            ToolbarItemGroup(placement: .primaryAction) {
                viewToggle(.toggleTasks, "checklist", isOn: model.showsTasks)
                viewToggle(.toggleFiles, "folder", isOn: model.showsFiles)
                viewToggle(.toggleTerminals, "terminal", isOn: model.showsTerminals)
                viewToggle(.toggleChatSidebar, "sidebar.trailing", isOn: model.showsDetails)
            }
        }
    }

    /// Looks pressed while its view is on screen.
    private func viewToggle(_ action: AppAction, _ symbol: String, isOn: Bool) -> some View {
        Toggle(
            action.title(in: model), systemImage: symbol,
            isOn: Binding { isOn } set: { _ in action.run(in: model) }
        )
        .toggleStyle(.button)
        .help(action.title(in: model))
        .disabled(!action.isEnabled(in: model))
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
        case .newWork: NewWorkView(session: session)
        case .needsYou: NeedsYouView(session: session)
        case .allProjects: AllProjectsView(session: session)
        case .allChats: AllChatsView(session: session)
        case .tasks(let id):
            if let project = session.overview.projects[id] {
                TasksView(session: session, project: project).id(id)
            } else {
                emptyState(session)
            }
        case .chat, nil:
            if let chat = model.chat {
                PanelView(layout: model.layout(of: chat), session: session, chat: chat)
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
                Text("Nothing here yet").font(.system(size: 16, weight: .semibold))
                Text("A \(ProjectWord.one) splits work into tasks. A quick chat is for everything else.")
                    .foregroundStyle(Theme.muted)
                HStack(spacing: 10) {
                    Button("New \(ProjectWord.one)") { AppAction.newProject.run(in: model) }
                        .buttonStyle(PrimaryButton())
                    Button("New chat") { AppAction.newChat.run(in: model) }
                        .buttonStyle(SecondaryButton())
                }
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
