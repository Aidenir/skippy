import SkipperCore
import SkipperProtocol
import SwiftUI

/// Tasks by where they stand, with what each does or waits for and its pull requests.
struct TaskGroups: View {
    let tasks: [ProjectTask]
    let session: ServerSession
    @State private var closed: Set<TaskStage> = [.done]

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            ForEach(session.overview.grouped(tasks), id: \.group) { group, tasks in
                VStack(alignment: .leading, spacing: 14) {
                    heading(group, tasks.count)
                    if !closed.contains(group) {
                        ForEach(tasks, id: \.id) { TaskSummary(task: $0, session: session) }
                    }
                }
            }
        }
    }

    private func heading(_ group: TaskStage, _ number: Int) -> some View {
        let isOpen = !closed.contains(group)
        return Button {
            if isOpen { closed.insert(group) } else { closed.remove(group) }
        } label: {
            HStack(spacing: 5) {
                Text("\(group.title) · \(number)")
                Image(systemName: "chevron.right")
                    .font(.system(size: 9, weight: .semibold))
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
                    .accessibilityHidden(true)
            }
            .font(.system(size: 12))
            .foregroundStyle(group == .needsYou ? Theme.blue : Theme.muted)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(group.title), \(count(number, "task", "tasks"))")
        .accessibilityValue(isOpen ? "Open" : "Closed")
    }
}

private struct TaskSummary: View {
    let task: ProjectTask
    let session: ServerSession
    @Environment(AppModel.self) private var model

    private var agentId: AgentId? { session.overview.chats(of: task.id).first?.agentId }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Button { model.open(task) } label: {
                SideRow(
                    title: task.title, isMuted: task.status == .done || task.status == .canceled
                ) {
                    StatusIcon(mark: StatusMark(task.status))
                } detail: {
                    detail
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            TaskPullRequests(task: task, session: session).padding(.leading, 25)
        }
        .modifier(TaskMenu(task: task, session: session))
    }

    @ViewBuilder private var detail: some View {
        let activity = session.overview.activity(of: task)
        if agentId != nil || activity != nil {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if let agentId { AgentName(id: agentId, session: session) }
                if let activity {
                    Text(activity).foregroundStyle(Theme.muted).lineLimit(2).help(activity)
                }
            }
            .font(.system(size: 12))
        }
    }
}

/// The open pull requests of a task, each with where it stands, and then the merged ones.
struct TaskPullRequests: View {
    let task: ProjectTask
    let session: ServerSession

    var body: some View {
        let all = session.overview.pullRequests(of: task.id)
        let open = all.filter(\.isOpen)
        let merged = all.filter { $0.details?.state == .merged }
        if !open.isEmpty || !merged.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(open, id: \.id) { pullRequest in
                    let isDraft = pullRequest.details?.draft == true
                    row("arrow.triangle.pull", isDraft ? Theme.muted : Theme.green) {
                        WebLink(text: "#\(pullRequest.number)", url: pullRequest.url)
                        // The line above can already say it.
                        if pullRequest.summary.asSentence != session.overview.activity(of: task) {
                            Text(pullRequest.summary)
                        }
                    }
                }
                if let last = merged.last {
                    row("arrow.triangle.merge", Theme.purple) {
                        // The older ones only matter as a number.
                        if merged.count == 1 {
                            WebLink(text: "#\(last.number)", url: last.url)
                            Text("merged")
                        } else {
                            Text("\(merged.count) merged")
                        }
                    }
                }
            }
            .font(.system(size: 12))
            .foregroundStyle(Theme.muted)
            .lineLimit(1)
        }
    }

    private func row(
        _ symbol: String, _ color: Color, @ViewBuilder content: () -> some View
    ) -> some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).foregroundStyle(color).frame(width: 14)
                .accessibilityHidden(true)
            content()
        }
    }
}
