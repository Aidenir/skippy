import SkipperCore
import SkipperProtocol
import SwiftUI

/// The left sidebar: which server, what needs an answer, the projects and chats, and the limits.
struct SidebarView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model

    private static let quickChatCount = 3

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ServerSwitcher(session: session)
            VStack(spacing: 1) {
                RowButton(action: { AppAction.newProject.run(in: model) }) {
                    symbol("plus")
                    Text("New \(ProjectWord.one) or chat")
                }
                .disabled(!AppAction.newProject.isEnabled(in: model))
                RowButton(
                    isSelected: model.destination == .needsYou,
                    action: { model.destination = .needsYou }
                ) {
                    symbol("tray")
                    Text("Needs you")
                    Spacer()
                    let waiting = session.overview.needsYou.count
                    if waiting > 0 {
                        Text("\(waiting)").font(.system(size: 12, weight: .semibold))
                    }
                }
            }
            work
            if !session.usage.isEmpty { UsageMeters(usage: session.usage) }
            Button("Settings", systemImage: "gearshape") { model.openSettings(.general) }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .font(.system(size: 15))
                .foregroundStyle(Theme.muted)
                .frame(width: 28, height: 28)
                .contentShape(.rect)
                .help("Settings (⌘,)")
        }
        .font(.system(size: 13))
        .padding(.horizontal, 12)
        .padding(.vertical, 14)
        .background(Theme.sidebar)
    }

    private var work: some View {
        let overview = session.overview
        let projects = overview.projectsByActivity
        let active = projects.filter { !$0.pinned && overview.isActive($0, now: .now) }
        let chats = overview.quickChats
        let pinnedChats = chats.filter { model.preferences.pinned.contains($0.id) }
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                let pinned = projects.filter(\.pinned)
                if !pinned.isEmpty || !pinnedChats.isEmpty {
                    section("Pinned") {
                        ForEach(pinned, id: \.id) { ProjectRow(project: $0, session: session) }
                        ForEach(pinnedChats, id: \.id) { ChatRow(chat: $0) }
                    }
                }
                section("Active") {
                    ForEach(active, id: \.id) { ProjectRow(project: $0, session: session) }
                    all("All \(ProjectWord.many)", "square.stack", .allProjects, overview.projects.count)
                }
                section("Quick chats") {
                    ForEach(recent(chats), id: \.id) { ChatRow(chat: $0) }
                    all("All chats", "bubble.left", .allChats, overview.chats.count)
                }
            }
        }
        .scrollIndicators(.automatic)
        .frame(maxHeight: .infinity)
    }

    /// The last few, and any other that is busy or needs an answer.
    private func recent(_ chats: [Chat]) -> [Chat] {
        let others = chats.filter { !model.preferences.pinned.contains($0.id) }
        let latest = Set(others.prefix(Self.quickChatCount).map(\.id))
        return others.filter {
            latest.contains($0.id) && $0.isActive(now: .now) || $0.status != .idle
        }
    }

    private func section(
        _ title: String, @ViewBuilder rows: () -> some View
    ) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.muted)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: 1) { rows() }
        }
    }

    private func all(
        _ title: String, _ name: String, _ destination: Destination, _ count: Int
    ) -> some View {
        RowButton(
            isSelected: model.destination == destination,
            action: { model.destination = destination }
        ) {
            symbol(name)
            Text(title)
            Spacer()
            Text("\(count)").font(.system(size: 12))
        }
        .foregroundStyle(Theme.muted)
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name).foregroundStyle(Theme.muted).frame(width: 16)
    }
}

/// A project, with its tasks below it. While it is not open, only those that are going on.
private struct ProjectRow: View {
    let project: Project
    let session: ServerSession
    @Environment(AppModel.self) private var model

    private var isSelected: Bool { model.project?.id == project.id }

    private var isOpen: Bool {
        isSelected || model.chat?.projectId == project.id
    }

    var body: some View {
        RowButton(
            isSelected: isSelected, action: { model.destination = .chat(project.chatId) }
        ) {
            Text(project.name)
                .fontWeight(isOpen ? .semibold : .regular)
                .lineLimit(1)
            Spacer(minLength: 0)
            if let status = session.overview.status(of: project) {
                StatusIcon(mark: StatusMark(status))
            }
        }
        .contextMenu {
            Button("Show all tasks") { model.destination = .tasks(project.id) }
            Divider()
            Button(project.pinned ? "Unpin" : "Pin") { model.togglePin(project) }
            Button("Rename…") { model.sheet = .renameProject(project) }
            Button("Archive…") { model.confirmArchive(project) }
        }
        tasks
    }

    @ViewBuilder private var tasks: some View {
        let all = session.overview.tasks(in: project.id)
        let shown = session.overview.sidebarTasks(in: project.id, isOpen: isOpen, now: .now)
        ForEach(shown, id: \.id) { task in
            RowButton(isSelected: model.chat?.taskId == task.id, action: { model.open(task) }) {
                StatusIcon(mark: StatusMark(task.status), size: 12)
                Text(task.title).lineLimit(1)
            }
            .font(.system(size: 12))
            .padding(.leading, 10)
            .modifier(TaskMenu(task: task, session: session))
        }
        if isOpen, !all.isEmpty {
            RowButton(
                isSelected: model.destination == .tasks(project.id),
                action: { model.destination = .tasks(project.id) }
            ) {
                Text("All \(count(all.count, "task", "tasks"))")
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.muted)
            .padding(.leading, 10)
        }
    }
}

private struct ChatRow: View {
    let chat: Chat
    @Environment(AppModel.self) private var model

    private var isSelected: Bool { model.destination == .chat(chat.id) }

    var body: some View {
        RowButton(isSelected: isSelected, action: { model.destination = .chat(chat.id) }) {
            Text(chat.name)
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
                    .contextMenu { Button("Rename…") { rename(other) } }
            }
            Divider().padding(.vertical, 4)
            RowButton(action: { rename(session) }) {
                Image(systemName: "pencil").foregroundStyle(Theme.muted).frame(width: 16)
                Text("Rename “\(session.server.name)”").lineLimit(1)
            }
            RowButton(action: {
                isOpen = false
                AppAction.addServer.run(in: model)
            }) {
                Image(systemName: "plus").foregroundStyle(Theme.muted).frame(width: 16)
                Text("Add a server")
            }
            RowButton(action: {
                isOpen = false
                AppAction.connections.run(in: model)
            }) {
                Image(systemName: "link").foregroundStyle(Theme.muted).frame(width: 16)
                Text("Linear and GitHub")
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(Theme.text)
        .padding(6)
        .frame(width: 290)
    }

    private func rename(_ other: ServerSession) {
        isOpen = false
        model.sheet = .renameServer(other.server)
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
            switch session.overview.needsYou.count {
            case 0: ""
            case 1: "1 needs you"
            case let count: "\(count) need you"
            }
        case .connecting: "Connecting"
        case .offline, .stopped: "Offline"
        }
    }
}
