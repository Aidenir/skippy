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
    private var plan: [PlanEntry] { timeline?.plan?.entries ?? [] }
    private var running: [Item] { timeline?.running ?? [] }

    var hasContent: Bool {
        task != nil || !tasks.isEmpty || !plan.isEmpty || !running.isEmpty
            || !terminals.isEmpty
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                if let task { TaskHeading(task: task, session: session) }
                if !pullRequests.isEmpty {
                    section("Pull requests", "\(pullRequests.count)") {
                        ForEach(pullRequests, id: \.id) { PullRequestCard(pullRequest: $0) }
                    }
                }
                if !tasks.isEmpty {
                    let done = tasks.filter { $0.status == .done }.count
                    section(
                        chat.taskId == nil ? "Tasks" : "Subtasks", "\(done) of \(tasks.count) done"
                    ) {
                        ForEach(tasks, id: \.id) { SidebarTask(task: $0, session: session) }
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
                        ForEach(running, id: \.id) { RunningRow(item: $0) }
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

private struct SideRow<Icon: View, Detail: View>: View {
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

private struct SidebarTask: View {
    let task: ProjectTask
    let session: ServerSession
    @Environment(AppModel.self) private var model

    var body: some View {
        Button { model.open(task) } label: {
            SideRow(title: task.title, isMuted: task.status == .done || task.status == .canceled) {
                StatusIcon(mark: StatusMark(task.status))
            } detail: {
                HStack(spacing: 6) {
                    if let agentId = session.overview.chats(of: task.id).first?.agentId {
                        AgentName(id: agentId, session: session)
                    }
                    Text(session.overview.detail(of: task))
                        .foregroundStyle(Theme.muted).lineLimit(1)
                }
                .font(.system(size: 12))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .modifier(TaskMenu(task: task, session: session))
    }
}

/// An agent with its color.
struct AgentName: View {
    let id: AgentId
    let session: ServerSession

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(Theme.agent(id)).frame(width: 6, height: 6)
            Text(session.agents.first { $0.id == id }?.name ?? id)
                .foregroundStyle(Theme.agent(id))
        }
    }
}

/// What a task's chat is about.
private struct TaskHeading: View {
    let task: ProjectTask
    let session: ServerSession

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

    var body: some View {
        switch item.content {
        case .subagent(let subagent):
            SideRow(title: subagent.title) {
                Image(systemName: "person.2").foregroundStyle(Theme.muted)
            } detail: {
                Text("Subagent").font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
        case .shell(let shell):
            SideRow(title: shell.command) {
                Image(systemName: "terminal").foregroundStyle(Theme.muted)
            } detail: {
                let last = shell.output.split(separator: "\n").last.map(String.init)
                Text(last ?? "Shell")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(1)
            }
        default: EmptyView()
        }
    }
}
