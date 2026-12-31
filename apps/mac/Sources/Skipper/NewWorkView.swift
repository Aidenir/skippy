import SkipperCore
import SkipperProtocol
import SwiftUI

/// Starts a project or a quick chat.
struct NewWorkView: View {
    enum Kind: CaseIterable {
        case project, chat

        var title: String {
            switch self {
            case .project: ProjectWord.capitalOne
            case .chat: "Quick chat"
            }
        }
    }

    @State var kind: Kind
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var agentId = ""
    @State private var options = AgentOptions(models: [], commands: [])
    /// Missing until the user picks something else than the agent's defaults.
    @State private var settings: ChatSettings?
    @State private var ticket: Ticket?
    @State private var folders: [String] = []
    @State private var folder = ""
    @State private var changesFolder = false
    @State private var keepsFolder = true
    /// Return chooses a folder then, instead of starting.
    @State private var isChoosingFolder = false
    @State private var message = ""
    @State private var failure: String?
    @State private var isCreating = false
    @State private var isCloning = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Picker("Kind", selection: $kind) {
                ForEach(Kind.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            if kind == .project {
                TicketPicker(ticket: $ticket)
                repositories
            } else {
                place
            }
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(
                    text: kind == .project
                        ? "What should the \(ProjectWord.one) do?" : "What should the agent do?")
                TextField(
                    ticket == nil || kind == .chat ? "Give it some work" : "Anything to add to the ticket?",
                    text: $message, axis: .vertical
                )
                .lineLimit(4...8)
                .modifier(FieldBox())
            }
            HStack(spacing: 12) {
                Picker("Agent", selection: $agentId) {
                    ForEach(model.session?.agents ?? [], id: \.id) { Text($0.name).tag($0.id) }
                }
                .fixedSize()
                if let session = model.session {
                    ModelMenu(
                        agentId: agentId, options: options,
                        settings: settings ?? session.defaults(for: agentId)
                    ) { settings = $0 }
                }
            }
            .task(id: agentId) { await loadOptions() }
            if let failure {
                Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
            }
            SheetButtons(action: "Start", isEnabled: canCreate, run: create)
        }
        .padding(20)
        .frame(width: 520)
        .background(Theme.card)
        .onAppear {
            agentId = model.session?.defaultAgentId ?? ""
        }
        // The folder field means something else for each kind.
        .onChange(of: kind) { folder = "" }
    }

    /// Where a quick chat starts. It is asked for once, and then only on request.
    @ViewBuilder private var place: some View {
        if let startFolder, !changesFolder {
            HStack(spacing: 8) {
                Image(systemName: "folder").foregroundStyle(Theme.muted)
                Text("Starts in \(startFolder)").lineLimit(1).truncationMode(.head)
                Spacer(minLength: 8)
                Button("Change") { changesFolder = true }.buttonStyle(.link)
            }
            .font(.system(size: 13))
        } else {
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(
                    text: startFolder == nil
                        ? "Start folder for all new chats. You choose it once, and can change it in Settings."
                        : "Folder on the server")
                folderField { _ in }
                if startFolder != nil {
                    Toggle("Use it for all new chats", isOn: $keepsFolder)
                }
            }
        }
    }

    private var startFolder: String? { model.session?.overview.settings.startFolder }

    private var repositories: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(text: "Repositories it works in")
                HStack(alignment: .top) {
                    folderField { path in
                        folder = path
                        addFolder()
                    }
                    Button(
                        isRepositoryAddress(folder) ? "Copy to server" : "Add", action: addFolder
                    )
                    .buttonStyle(SecondaryButton())
                    .disabled(cleaned(folder).isEmpty)
                }
                .disabled(isCloning)
                if isCloning { CloningNote() }
            }
            ForEach(folders, id: \.self) { path in
                HStack(spacing: 8) {
                    Image(systemName: "folder").foregroundStyle(Theme.muted)
                    Text(path).lineLimit(1).truncationMode(.head)
                    Spacer(minLength: 8)
                    Button("Remove") { folders.removeAll { $0 == path } }.buttonStyle(.link)
                }
                .font(.system(size: 13))
            }
        }
    }

    @ViewBuilder private func folderField(choose: @escaping (String) -> Void) -> some View {
        if let session = model.session {
            FolderField(
                session: session, text: $folder,
                prompt: kind == .project
                    ? "Search, type a path, or paste an address" : "Search, or type a path",
                repositoriesOnly: kind == .project,
                isChoosing: $isChoosingFolder, choose: choose)
        }
    }

    private func add(_ path: String) {
        let path = cleaned(path)
        if !path.isEmpty, !folders.contains(path) { folders.append(path) }
        folder = ""
    }

    private func addFolder() {
        guard let session = model.session else { return }
        Task { failure = await addTyped(on: session) }
    }

    /// Adds what is in the field. An address is copied to the server first.
    /// Returns what went wrong, if anything.
    private func addTyped(on session: ServerSession) async -> String? {
        guard isRepositoryAddress(folder) else {
            add(folder)
            return nil
        }
        // Return in the field can also press Start.
        guard !isCloning else { return "The repository is still being copied." }
        isCloning = true
        defer { isCloning = false }
        switch await session.clone(folder) {
        case .success(let path):
            add(path)
            return nil
        case .failure(let problem): return problem.message
        }
    }

    private func cleaned(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var canCreate: Bool {
        guard !isCreating, !isCloning, !isChoosingFolder, !agentId.isEmpty else { return false }
        return kind == .project
            ? ticket != nil || !cleaned(message).isEmpty
            : !asksForFolder || !cleaned(folder).isEmpty
    }

    private var asksForFolder: Bool { startFolder == nil || changesFolder }

    /// Each agent has its own models, so a choice for one does not stay for the other.
    private func loadOptions() async {
        settings = nil
        options = AgentOptions(models: [], commands: [])
        guard let session = model.session, !agentId.isEmpty else { return }
        if case .success(let found) = await session.findOptions(for: agentId), !Task.isCancelled {
            options = found
        }
    }

    /// Returns what went wrong, if anything.
    private func createChat() async -> String? {
        // The settings window can pick another server while this one answers.
        guard let session = model.session else { return nil }
        var place: String?
        if asksForFolder {
            let path = cleaned(folder)
            if startFolder == nil || keepsFolder {
                let edit = EditSettings(
                    startFolder: path, defaultAgentId: nil, agentDefaults: nil)
                if case .failed(let problem) = await session.perform(.editSettings(edit)) {
                    return problem.message
                }
            } else {
                place = path
            }
        }
        return await model.createChat(
            on: session, agentId: agentId, settings: settings, folder: place, message: cleaned(message))
    }

    private func create() {
        isCreating = true
        Task {
            failure =
                switch kind {
                case .project: await createProject()
                case .chat: await createChat()
                }
            isCreating = false
            if failure == nil { dismiss() }
        }
    }

    /// Returns what went wrong, if anything.
    private func createProject() async -> String? {
        // Another server can be on screen once a repository has been copied.
        guard let session = model.session else { return nil }
        // A folder that was typed but not added is meant as well.
        if let problem = await addTyped(on: session) { return problem }
        return await model.createProject(
            CreateProject(
                title: nil, agentId: agentId, ticketId: ticket?.id, repositoryFolders: folders),
            settings: settings, on: session, message: firstMessage)
    }

    /// A ticket alone would leave the project's agent with nothing to do.
    private var firstMessage: String {
        let text = cleaned(message)
        guard let ticket, text.isEmpty else { return text }
        return "Start on \(ticket.key)."
    }
}

struct CloningNote: View {
    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Copying it to the server. This can take a few minutes.")
                .foregroundStyle(Theme.muted)
        }
        .font(.system(size: 13))
    }
}

/// Finds a ticket in Linear to start from.
private struct TicketPicker: View {
    @Binding var ticket: Ticket?
    @Environment(AppModel.self) private var model
    @State private var search = ""
    @State private var found: [Ticket] = []
    @State private var failure: String?

    private var isConnected: Bool {
        model.session?.overview.services[.linear]?.state == .connected
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            FieldLabel(text: "Linear ticket, if there is one")
            if let ticket {
                HStack(spacing: 8) {
                    Text(ticket.key).foregroundStyle(Theme.muted)
                    Text(ticket.title).lineLimit(1)
                    Spacer(minLength: 8)
                    Button("Change") { self.ticket = nil }.buttonStyle(.link)
                }
                .font(.system(size: 13))
                .modifier(FieldBox())
            } else if isConnected {
                TextField("Search, or paste a link", text: $search).modifier(FieldBox())
                results
            } else {
                HStack(spacing: 8) {
                    Text("Linear is not connected.").foregroundStyle(Theme.muted)
                    Button("Connect it") {
                        model.openSettings(.connections)
                    }
                    .buttonStyle(.link)
                }
                .font(.system(size: 13))
            }
        }
        .task(id: "\(search)-\(isConnected)-\(ticket == nil)") { await find() }
    }

    @ViewBuilder private var results: some View {
        if let failure {
            Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
        } else if !found.isEmpty {
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(found, id: \.id) { ticket in
                        RowButton(action: { self.ticket = ticket }) {
                            Text(ticket.key).foregroundStyle(Theme.muted)
                            Text(ticket.title).lineLimit(1)
                            Spacer(minLength: 8)
                            Text(ticket.state.name).foregroundStyle(Theme.muted)
                        }
                    }
                }
            }
            .font(.system(size: 13))
            .frame(height: min(CGFloat(found.count) * 32, 160))
        }
    }

    private func find() async {
        guard isConnected, ticket == nil, let session = model.session else { return }
        // Waits for a pause in the typing.
        if !search.isEmpty { try? await Task.sleep(for: .milliseconds(300)) }
        if Task.isCancelled { return }
        let result = await session.findTickets(search)
        if Task.isCancelled { return }
        switch result {
        case .success(let tickets):
            found = tickets
            failure = nil
        case .failure(let problem):
            found = []
            failure = problem.message
        }
    }
}
