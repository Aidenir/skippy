import SkipperCore
import SkipperProtocol
import SwiftUI

/// Beside the chat: its tasks or pull requests, the agent's own to-do list and what is running.
struct ChatSidebar: View {
    let session: ServerSession
    let chat: Chat
    let timeline: Timeline?
    /// Those that are not on screen.
    let terminals: [ShellTerminal]
    @Environment(AppModel.self) private var model

    /// Only in the project's own chat. A task's chat shows its subtasks.
    private var tasks: [ProjectTask] {
        if let taskId = chat.taskId { return session.overview.subtasks(of: taskId) }
        return chat.projectId.map(session.overview.tasks(in:)) ?? []
    }
    private var task: ProjectTask? { chat.taskId.flatMap { session.overview.tasks[$0] } }
    private var pullRequests: [PullRequest] {
        task.map { session.overview.pullRequests(of: $0.id) } ?? []
    }
    private var webPages: [WebPage] { session.overview.webPages(beside: chat) }
    private var plan: [PlanEntry] { timeline?.plan?.entries ?? [] }
    /// The project's own chat shows what runs anywhere in the project.
    private var running: [Item] {
        if chat.taskId == nil, let projectId = chat.projectId {
            return session.overview.work(inProject: projectId)
        }
        return session.overview.work(inChat: chat.id)
    }

    var hasContent: Bool {
        task != nil || !tasks.isEmpty || !plan.isEmpty || !running.isEmpty
            || !terminals.isEmpty || !webPages.isEmpty
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                if !hasContent {
                    Text(
                        "Nothing here yet. The agent’s plan, tasks, pull requests, web pages and what is running show up here."
                    )
                    .font(.system(size: 13)).foregroundStyle(Theme.muted)
                    .fixedSize(horizontal: false, vertical: true)
                }
                if let task {
                    TaskHeading(
                        task: task, session: session, folders: session.overview.changes(for: chat))
                }
                if !pullRequests.isEmpty {
                    section("Pull requests", "\(pullRequests.count)") {
                        ForEach(pullRequests, id: \.id) { PullRequestCard(pullRequest: $0) }
                    }
                }
                if !webPages.isEmpty {
                    section("Web pages", "\(webPages.count)") {
                        ForEach(webPages, id: \.id) {
                            WebPageRow(page: $0, chat: chat, session: session)
                        }
                    }
                }
                if !tasks.isEmpty {
                    let done = tasks.filter { $0.status == .done }.count
                    section(
                        chat.taskId == nil ? "Tasks" : "Subtasks", "\(done) of \(tasks.count) done"
                    ) {
                        TaskGroups(tasks: tasks, session: session)
                    }
                }
                if !plan.isEmpty {
                    let done = plan.filter { $0.status == .completed }.count
                    section("Agent’s plan", "\(done) of \(plan.count) done") {
                        ForEach(plan.indices, id: \.self) { PlanRow(entry: plan[$0]) }
                    }
                }
                if !running.isEmpty {
                    section("Running now", "\(running.count)") {
                        ForEach(running, id: \.id) { item in
                            RunningRow(item: item, other: item.chatId == chat.id ? nil : session.overview.chats[item.chatId])
                        }
                    }
                }
                if !terminals.isEmpty {
                    section("Open terminals", "\(terminals.count)") {
                        ForEach(terminals, id: \.id) { terminal in
                            Button { model.show(.terminal(terminal.id), in: chat) } label: {
                                SideRow(title: terminal.name) {
                                    Image(systemName: "terminal").foregroundStyle(Theme.muted)
                                } detail: {
                                    EmptyView()
                                }
                                .contentShape(.rect)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 18)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Theme.sidebar)
    }

    private func section(
        _ title: String, _ count: String, @ViewBuilder rows: () -> some View
    ) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Text(title).font(.system(size: 13, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                Text(count).font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
            rows()
        }
    }
}

struct SideRow<Icon: View, Detail: View>: View {
    let title: String
    var isMuted = false
    @ViewBuilder let icon: Icon
    @ViewBuilder let detail: Detail

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            icon.frame(width: 15, height: 15).padding(.top, 1)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.system(size: 13)).foregroundStyle(isMuted ? Theme.muted : Theme.text)
                detail
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// An agent with its color.
struct AgentName: View {
    let id: AgentId
    let session: ServerSession

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(Theme.agent(id)).frame(width: 6, height: 6)
            Text(session.name(ofAgent: id))
                .foregroundStyle(Theme.agent(id))
        }
    }
}

/// What a task's chat is about.
private struct TaskHeading: View {
    let task: ProjectTask
    let session: ServerSession
    let folders: [ChangesSource]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                StatusIcon(mark: StatusMark(task.status))
                Text(StatusMark(task.status).label).font(.system(size: 13, weight: .semibold))
                Spacer(minLength: 0)
                if let ticket = task.ticketId.flatMap({ session.overview.tickets[$0] }) {
                    TicketLink(ticket: ticket).font(.system(size: 12))
                }
            }
            if let progress = task.progress, !progress.isEmpty {
                Text(progress).font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
            // A pull request has its own card with this button.
            ForEach(folders, id: \.self) { source in
                if case .worktree = source {
                    ShowChangesButton(
                        source: source, task: task,
                        title: folders.count == 1
                            ? "Show code changes"
                            : "Show code changes in \(session.overview.name(of: source))")
                }
            }
        }
    }
}

private struct PlanRow: View {
    let entry: PlanEntry

    var body: some View {
        SideRow(title: entry.text, isMuted: entry.status == .completed) {
            switch entry.status {
            case .completed:
                Image(systemName: "checkmark").foregroundStyle(Theme.muted)
                    .accessibilityLabel("Done")
            case .inProgress: StatusIcon(mark: .working)
            case .pending: StatusIcon(mark: .waiting)
            }
        } detail: {
            EmptyView()
        }
    }
}

private struct RunningRow: View {
    let item: Item
    /// The chat it runs in, when that is not the one on screen.
    let other: Chat?
    @Environment(AppModel.self) private var model

    var body: some View {
        if let other {
            Button { model.destination = .chat(other.id) } label: {
                row.frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .help("Open “\(other.name)”")
        } else {
            row
        }
    }

    @ViewBuilder private var row: some View {
        switch item.content {
        case .subagent(let subagent):
            SideRow(title: subagent.title) {
                Image(systemName: "person.2").foregroundStyle(Theme.muted)
            } detail: {
                Text(other?.name ?? "Subagent")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(1)
            }
        case .shell(let shell):
            SideRow(title: shell.command) {
                Image(systemName: "terminal").foregroundStyle(Theme.muted)
            } detail: {
                let last = shell.output.split(separator: "\n").last.map(String.init)
                Text(other?.name ?? last ?? "Shell")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(1)
            }
        default: EmptyView()
        }
    }
}
