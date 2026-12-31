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

    /// Where the work starts.
    private enum Place: Hashable {
        case folder(String)
        /// One that is typed in.
        case other
        /// Only for projects.
        case nowhere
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
    /// Missing until the user picks something else than the usual start folder.
    @State private var place: Place?
    /// What is typed for another start folder.
    @State private var otherFolder = ""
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
            if kind == .project { TicketPicker(ticket: $ticket) }
            if kind == .chat || projectsHaveStartFolders { startFolder }
            if kind == .project { repositories }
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
    }

    /// The usual start folder is chosen already, so that most work starts without a choice.
    private var startFolder: some View {
        VStack(alignment: .leading, spacing: 6) {
            FieldLabel(text: "Start folder")
            if !startFolders(on: model.session).isEmpty || kind == .project {
                Picker("Start folder", selection: Binding { chosenPlace } set: { place = $0 }) {
                    ForEach(startFolders(on: model.session), id: \.self) { path in
                        let folder = Folder(path: path, isRepository: false)
                        Text("\(folder.name)  (\(path))").tag(Place.folder(path))
                    }
                    Divider()
                    Text("Another folder…").tag(Place.other)
                    if kind == .project { Text("None").tag(Place.nowhere) }
                }
                .labelsHidden()
            }
            if chosenPlace == .other, let session = model.session {
                FolderField(
                    session: session, text: $otherFolder, isChoosing: $isChoosingFolder
                ) { otherFolder = $0 }
                Toggle("Keep it in the list of start folders", isOn: $keepsFolder)
            }
            // Picking a folder is the user's yes to this, so it has to be said here.
            if kind == .project, chosenPlace != .nowhere {
                Text("Agents can use every repository in it that you trust, without asking again.")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
        }
    }

    private func startFolders(on session: ServerSession?) -> [String] {
        session?.overview.settings.foldersToStartIn ?? []
    }

    private var projectsHaveStartFolders: Bool {
        model.session?.overview.settings.projectsHaveStartFolders ?? false
    }

    private var chosenPlace: Place {
        if kind == .project, !projectsHaveStartFolders { return .nowhere }
        switch place {
        // Only a project can do without.
        case .nowhere where kind == .chat: break
        case .some(let place): return place
        case nil: break
        }
        if let usual = startFolders(on: model.session).first { return .folder(usual) }
        return kind == .project ? .nowhere : .other
    }

    private var repositories: some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(
                    text: chosenPlace == .nowhere
                        ? "Repositories it works in" : "Other repositories it works in")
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
                prompt: "Search, type a path, or paste an address", repositoriesOnly: true,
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
        if chosenPlace == .other, cleaned(otherFolder).isEmpty { return false }
        return kind == .chat || ticket != nil || !cleaned(message).isEmpty
    }

    /// Each agent has its own models, so a choice for one does not stay for the other.
    private func loadOptions() async {
        settings = nil
        options = AgentOptions(models: [], commands: [])
        guard let session = model.session, !agentId.isEmpty else { return }
        if case .success(let found) = await session.findOptions(for: agentId), !Task.isCancelled {
            options = found
        }
    }

    /// The folder to start in, once it is on the server's list if the user wants that.
    private func findPlace(on session: ServerSession) async -> Result<String?, SearchFailure> {
        switch chosenPlace {
        case .nowhere: return .success(nil)
        case .folder(let path): return .success(path)
        case .other:
            let path = cleaned(otherFolder)
            if keepsFolder {
                let edit = session.overview.settings.adding(startFolder: path)
                if case .failed(let problem) = await session.perform(.editSettings(edit)) {
                    return .failure(SearchFailure(message: problem.message))
                }
            }
            return .success(path)
        }
    }

    /// Returns what went wrong, if anything.
    private func createChat() async -> String? {
        // The settings window can pick another server while this one answers.
        guard let session = model.session else { return nil }
        switch await findPlace(on: session) {
        case .failure(let problem): return problem.message
        case .success(let place):
            return await model.createChat(
                on: session, agentId: agentId, settings: settings, folder: place,
                message: cleaned(message))
        }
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
        switch await findPlace(on: session) {
        case .failure(let problem): return problem.message
        case .success(let place):
            return await model.createProject(
                CreateProject(
                    title: nil, agentId: agentId, ticketId: ticket?.id, repositoryFolders: folders,
                    startFolder: place),
                settings: settings, on: session, message: firstMessage)
        }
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
