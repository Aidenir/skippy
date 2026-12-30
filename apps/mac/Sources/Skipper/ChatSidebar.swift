import SkipperCore
import SkipperProtocol
import SwiftUI

/// Beside the chat: its tasks, the agent's own to-do list and what is running.
struct ChatSidebar: View {
    let session: ServerSession
    let chat: Chat
    let timeline: Timeline?
    @Environment(AppModel.self) private var model

    private var tasks: [TaskSummary] { session.extras.tasks[chat.id] ?? [] }
    private var plan: [PlanEntry] { timeline?.plan?.entries ?? [] }
    private var running: [Item] { timeline?.running ?? [] }

    var hasContent: Bool { !tasks.isEmpty || !plan.isEmpty || !running.isEmpty }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                if !tasks.isEmpty {
                    let merged = tasks.filter { $0.state == .merged }.count
                    section("Tasks", "\(merged) of \(tasks.count) merged") {
                        ForEach(tasks) { TaskRow(task: $0, agents: session.agents) }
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

private struct TaskRow: View {
    let task: TaskSummary
    let agents: [Agent]

    var body: some View {
        SideRow(title: task.title) {
            StatusIcon(mark: StatusMark(task.state))
        } detail: {
            HStack(spacing: 6) {
                if let id = task.agentId {
                    Circle().fill(Theme.agent(id)).frame(width: 6, height: 6)
                    Text(agents.first { $0.id == id }?.name ?? id)
                        .foregroundStyle(Theme.agent(id))
                }
                Text(task.detail).foregroundStyle(Theme.muted)
            }
            .font(.system(size: 12))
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
