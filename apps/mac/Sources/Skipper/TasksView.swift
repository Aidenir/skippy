import SkipperCore
import SkipperProtocol
import SwiftUI

/// Every task and ticket of a project, and the repositories it works in.
struct TasksView: View {
    let session: ServerSession
    let project: Project
    @Environment(AppModel.self) private var model
    @State private var folder = ""
    @State private var isCloning = false

    private var overview: Overview { session.overview }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                heading
                tasks
                repositories
                automatic
                allowed
            }
            .padding(24)
            .frame(maxWidth: 1100)
            .frame(maxWidth: .infinity)
        }
        .font(.system(size: 13))
        .background(Theme.panel)
    }

    private var heading: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(project.name).font(.system(size: 18, weight: .semibold))
                if let ticket = project.ticketId.flatMap({ overview.tickets[$0] }) {
                    HStack(spacing: 8) {
                        TicketLink(ticket: ticket)
                        Text(ticket.state.name).foregroundStyle(Theme.muted)
                    }
                }
            }
            Spacer()
            Button("\(ProjectWord.capitalOne) chat") { model.destination = .chat(project.chatId) }
                .buttonStyle(SecondaryButton())
            Button("New task") { AppAction.newTask.run(in: model) }
                .buttonStyle(PrimaryButton())
                .disabled(!AppAction.newTask.isEnabled(in: model))
        }
    }

    @ViewBuilder private var tasks: some View {
        let rows = overview.taskRows(in: project.id)
        if rows.isEmpty {
            Text("No tasks yet. Ask for them in the \(ProjectWord.one) chat, or add one here.")
                .foregroundStyle(Theme.muted)
                .padding(.vertical, 20)
        } else {
            VStack(spacing: 0) {
                TaskColumns {
                    Text("Task")
                } ticket: {
                    Text("Ticket")
                } state: {
                    Text("In Linear")
                } agent: {
                    Text("Who")
                } now: {
                    Text("")
                }
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
                ForEach(rows) { row in
                    Rectangle().fill(Theme.line).frame(height: 1)
                    TaskLine(row: row, session: session)
                }
            }
            .background(Theme.card, in: .rect(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.line))
        }
    }

    private var automatic: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle(
                "Fix failing checks and review comments without being asked",
                isOn: Binding {
                    project.automaticFixes
                } set: { isOn in
                    model.perform(
                        .editProject(
                            EditProject(
                                projectId: project.id, title: nil, agentId: nil, pinned: nil,
                                archived: nil, automaticFixes: isOn)))
                }
            )
            Text("Skipper asks you when three attempts in a row did not help.")
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
        }
        .disabled(session.status != .online)
    }

    @ViewBuilder private var allowed: some View {
        let answers = overview.standingAnswers(in: project.id)
        if !answers.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                Text("What you allowed").font(.system(size: 13, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                StandingAnswerList(answers: answers, overview: overview) { model.takeBack($0) }
            }
            .frame(maxWidth: 560)
        }
    }

    private var repositories: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Repositories").font(.system(size: 13, weight: .semibold))
                .accessibilityAddTraits(.isHeader)
            ForEach(overview.repositories(of: project), id: \.id) { repository in
                if repository.trust == .undecided {
                    TrustCard(repository: repository)
                } else {
                    row(repository)
                }
            }
            HStack(alignment: .top, spacing: 8) {
                FolderField(
                    session: session, text: $folder, prompt: "Add a repository, or paste an address",
                    repositoriesOnly: true
                ) { _ in addRepository() }
                Button(
                    isRepositoryAddress(folder) ? "Copy to server" : "Add", action: addRepository
                )
                .buttonStyle(SecondaryButton())
                .disabled(folder.isEmpty)
            }
            .disabled(isCloning)
            .frame(maxWidth: 560)
            if isCloning { CloningNote() }
        }
    }

    private func row(_ repository: Repository) -> some View {
        HStack(spacing: 10) {
            Text(repository.name)
            Text(repository.folder).foregroundStyle(Theme.muted)
                .lineLimit(1).truncationMode(.head)
            Spacer(minLength: 8)
            if repository.trust == .refused {
                Text("Agents may not work here").foregroundStyle(Theme.muted)
                Button("Trust it") {
                    model.perform(
                        .trustRepository(
                            TrustRepository(repositoryId: repository.id, trusted: true)))
                }
                .buttonStyle(.link)
            }
            Button("Take out") {
                model.perform(
                    .removeRepository(
                        RemoveRepository(projectId: project.id, repositoryId: repository.id)))
            }
            .buttonStyle(.link)
            .help("Takes it out of the \(ProjectWord.one). Nothing is deleted.")
        }
    }

    private func addRepository() {
        let path = folder.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !path.isEmpty else { return }
        guard isRepositoryAddress(path) else {
            model.perform(.addRepository(AddRepository(projectId: project.id, folder: path)))
            folder = ""
            return
        }
        // By the time it is there, another project or server can be on screen.
        let (session, projectId) = (session, project.id)
        isCloning = true
        Task {
            defer { isCloning = false }
            switch await session.clone(path) {
            case .success(let new):
                model.perform(
                    .addRepository(AddRepository(projectId: projectId, folder: new)), on: session)
                folder = ""
            case .failure(let problem): model.alert = problem.message
            }
        }
    }
}

/// Keeps the columns of the heading and the rows in line.
private struct TaskColumns<A: View, B: View, C: View, D: View, E: View>: View {
    @ViewBuilder let task: A
    @ViewBuilder let ticket: B
    @ViewBuilder let state: C
    @ViewBuilder let agent: D
    @ViewBuilder let now: E

    var body: some View {
        HStack(spacing: 14) {
            HStack(spacing: 10) { task }
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 0) { ticket }.frame(width: 80, alignment: .leading)
            HStack(spacing: 0) { state }.frame(width: 90, alignment: .leading)
            HStack(spacing: 0) { agent }.frame(width: 80, alignment: .leading)
            HStack(spacing: 8) { now }.frame(width: 120, alignment: .leading)
        }
        .lineLimit(1)
        .padding(.horizontal, 14)
        .frame(minHeight: 40)
    }
}

private struct TaskLine: View {
    let row: TaskRow
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var isHovered = false

    private var task: ProjectTask { row.task }

    var body: some View {
        let ticket = task.ticketId.flatMap { session.overview.tickets[$0] }
        TaskColumns {
            StatusIcon(mark: StatusMark(task.status))
            VStack(alignment: .leading, spacing: 4) {
                Text(task.title).help(task.title)
                if let activity = session.overview.activity(of: task) {
                    Text(activity).font(.system(size: 12)).foregroundStyle(Theme.muted)
                        .help(activity)
                }
                TaskPullRequests(task: task, session: session)
            }
            .padding(.vertical, 9)
        } ticket: {
            if let ticket {
                TicketLink(ticket: ticket)
            } else {
                Text(task.ticketId == nil ? "No ticket" : "Reading").foregroundStyle(Theme.muted)
            }
        } state: {
            Text(ticket?.state.name ?? "").foregroundStyle(Theme.muted)
        } agent: {
            if let agentId = session.overview.chats(of: task.id).first?.agentId {
                AgentName(id: agentId, session: session)
            } else {
                Text("Nobody").foregroundStyle(Theme.muted)
            }
        } now: {
            now
        }
        .padding(.leading, CGFloat(row.depth) * 24)
        .background(isHovered ? Theme.selection : .clear)
        .contentShape(.rect)
        .onTapGesture { if hasChat { model.open(task) } }
        .onHover { isHovered = $0 }
        .modifier(TaskMenu(task: task, session: session))
    }

    private var hasChat: Bool { !session.overview.chats(of: task.id).isEmpty }

    @ViewBuilder private var now: some View {
        let ready = session.overview.pullRequests(of: task.id).filter(\.isReady)
        if let first = ready.first {
            MergeButton(pullRequest: first)
        } else if task.status == .needsYou, hasChat {
            Button("Answer") { model.open(task) }.buttonStyle(SecondaryButton())
        } else if canStart {
            Button("Start") { start() }.buttonStyle(SecondaryButton())
        }
    }

    private var canStart: Bool {
        task.closed == nil && !hasChat && task.status == .notStarted
            && session.overview.subtasks(of: task.id).isEmpty
    }

    private func start() {
        model.perform(.startTask(StartTask(taskId: task.id, agentId: nil)))
    }
}

/// What can be done with a task, on a right click.
struct TaskMenu: ViewModifier {
    let task: ProjectTask
    let session: ServerSession
    @Environment(AppModel.self) private var model

    func body(content: Content) -> some View {
        let chats = session.overview.chats(of: task.id)
        content.contextMenu {
            if !chats.isEmpty {
                Button("Open chat") { model.open(task) }
            } else if task.closed == nil {
                ForEach(session.agents, id: \.id) { agent in
                    Button("Start with \(agent.name)") {
                        model.perform(
                            .startTask(StartTask(taskId: task.id, agentId: agent.id)))
                    }
                }
            }
            Button("Edit…") { model.sheet = .editTask(task) }
            Divider()
            if task.closed == nil {
                Button("Mark as done…") { model.confirmClose(task, as: .done) }
                Button("Cancel task…") { model.confirmClose(task, as: .canceled) }
            } else {
                Button("Open again") {
                    model.perform(.closeTask(CloseTask(taskId: task.id, closed: nil)))
                }
            }
        }
    }
}
