import SkipperCore
import SkipperProtocol
import SwiftUI

/// Starts a project or a quick chat.
struct NewWorkView: View {
    enum Kind: String, CaseIterable {
        case project = "Project"
        case chat = "Quick chat"
    }

    @State var kind: Kind
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var agentId = ""
    @State private var ticket: Ticket?
    @State private var folders: [String] = []
    @State private var folder = ""
    @State private var message = ""
    @State private var failure: String?
    @State private var isCreating = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Picker("Kind", selection: $kind) {
                ForEach(Kind.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            if kind == .project {
                TicketPicker(ticket: $ticket)
                repositories
            } else {
                folderField("Folder on the server", known: chatFolders) { folder = $0 }
            }
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(
                    text: kind == .project
                        ? "What should the project do?" : "What should the agent do?")
                TextField(
                    ticket == nil || kind == .chat ? "Give it some work" : "Anything to add to the ticket?",
                    text: $message, axis: .vertical
                )
                .lineLimit(4...8)
                .modifier(FieldBox())
            }
            Picker("Agent", selection: $agentId) {
                ForEach(model.session?.agents ?? [], id: \.id) { Text($0.name).tag($0.id) }
            }
            .fixedSize()
            if let failure {
                Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
            }
            SheetButtons(action: "Start", isEnabled: canCreate, run: create)
        }
        .padding(20)
        .frame(width: 520)
        .background(Theme.card)
        .onAppear {
            if model.chat?.projectId == nil { folder = model.chat?.folder ?? "" }
            agentId = model.chat?.agentId ?? model.session?.agents.first?.id ?? ""
        }
        // The folder field means something else for each kind.
        .onChange(of: kind) { folder = "" }
    }

    private var repositories: some View {
        VStack(alignment: .leading, spacing: 8) {
            folderField("Repositories it works in", known: repositoryFolders) { add($0) }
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

    private func folderField(
        _ label: String, known: [String], choose: @escaping (String) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            FieldLabel(text: label)
            HStack {
                TextField("/path/to/the/repository", text: $folder).modifier(FieldBox())
                if kind == .project {
                    Button("Add") { add(folder) }
                        .buttonStyle(SecondaryButton())
                        .disabled(cleaned(folder).isEmpty)
                }
                if !known.isEmpty {
                    Menu("Recent") {
                        ForEach(known.prefix(10), id: \.self) { path in
                            Button(path) { choose(path) }
                        }
                    }
                    .fixedSize()
                }
            }
        }
    }

    /// Folders that other quick chats work in, most recent first.
    private var chatFolders: [String] {
        var seen: Set<String> = []
        return (model.session?.overview.quickChats ?? []).map(\.folder)
            .filter { seen.insert($0).inserted }
    }

    private var repositoryFolders: [String] {
        (model.session?.overview.repositories.values.map(\.folder) ?? []).sorted()
            .filter { !folders.contains($0) }
    }

    private func add(_ path: String) {
        let path = cleaned(path)
        if !path.isEmpty, !folders.contains(path) { folders.append(path) }
        folder = ""
    }

    private func cleaned(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var canCreate: Bool {
        guard !isCreating, !agentId.isEmpty else { return false }
        return kind == .project
            ? ticket != nil || !cleaned(message).isEmpty : !cleaned(folder).isEmpty
    }

    private func create() {
        // A folder that was typed but not added is meant as well.
        if kind == .project { add(folder) }
        isCreating = true
        Task {
            failure =
                switch kind {
                case .project:
                    await model.createProject(
                        CreateProject(
                            title: nil, agentId: agentId, ticketId: ticket?.id,
                            repositoryFolders: folders), message: firstMessage)
                case .chat:
                    await model.createChat(
                        agentId: agentId, folder: cleaned(folder), message: cleaned(message))
                }
            isCreating = false
            if failure == nil { dismiss() }
        }
    }

    /// A ticket alone would leave the project's agent with nothing to do.
    private var firstMessage: String {
        let text = cleaned(message)
        guard let ticket, text.isEmpty else { return text }
        return "Start on \(ticket.key)."
    }
}

/// Finds a ticket in Linear to start from.
private struct TicketPicker: View {
    @Binding var ticket: Ticket?
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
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
                        model.destination = .connections
                        dismiss()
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
