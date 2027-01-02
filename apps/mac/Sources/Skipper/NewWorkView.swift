import SkipperCore
import SkipperProtocol
import SwiftUI

/// An empty chat. The first message starts the project or quick chat.
struct NewWorkView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var isTypingFolder = false
    @State private var isChoosingTicket = false

    private var work: NewWork { model.work(on: session) }

    var body: some View {
        VStack(spacing: 0) {
            introduction.frame(maxWidth: .infinity, maxHeight: .infinity)
            VStack(alignment: .leading, spacing: 10) {
                if let failure = work.failure {
                    Text(failure).foregroundStyle(Theme.red).textSelection(.enabled)
                }
                choices
                ComposerView(session: session, chat: nil)
            }
            .font(.system(size: 13))
            .frame(maxWidth: 860)
            .padding(.horizontal, 20)
            .padding(.bottom, 18)
        }
    }

    private var introduction: some View {
        VStack(spacing: 14) {
            if work.isStarting {
                ProgressView().controlSize(.small)
            } else {
                Picker(
                    "Kind",
                    selection: Binding {
                        work.kind
                    } set: { kind in
                        model.changeWork(on: session) { $0.kind = kind }
                    }
                ) {
                    ForEach(NewWork.Kind.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                Text(explanation)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.muted)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 420)
            }
        }
        .padding(24)
    }

    private var explanation: String {
        switch work.kind {
        case .chat: return "One agent, for everything that is not a \(ProjectWord.one)."
        case .project:
            let start = "A \(ProjectWord.one) splits work into tasks. Type @ to add a repository, now or later."
            guard case .folder = place else { return start }
            // Starting there is the user's yes to this, so it has to be said here.
            return "\(start) Agents can also use every repository in the start folder that you trust, without asking again."
        }
    }

    private var choices: some View {
        HStack(spacing: 16) {
            if work.kind == .chat || settings.projectsHaveStartFolders { startFolder }
            if work.kind == .project { ticket }
        }
        .lineLimit(1)
        .disabled(work.isStarting)
    }

    // MARK: Start folder

    private var settings: ServerSettings { session.overview.settings }
    private var place: NewWork.Place? { work.place(with: settings) }

    /// The usual ones, and the one that was typed in.
    private var folders: [String] {
        let usual = settings.foldersToStartIn
        guard case .folder(let path) = place, !usual.contains(path) else { return usual }
        return usual + [path]
    }

    private var startFolder: some View {
        Menu {
            Picker("Start folder", selection: Binding { place } set: { choose($0) }) {
                ForEach(folders, id: \.self) { path in
                    Text("\(name(of: path))  (\(path))").tag(Optional(NewWork.Place.folder(path)))
                }
                if work.kind == .project { Text("None").tag(Optional(NewWork.Place.nowhere)) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            Button("Another folder…") { isTypingFolder = true }
        } label: {
            Label(placeName, systemImage: "folder")
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Start folder")
        .popover(isPresented: $isTypingFolder, arrowEdge: .top) {
            OtherFolder(session: session) { path in
                choose(.folder(path))
                isTypingFolder = false
            }
        }
    }

    private func choose(_ place: NewWork.Place?) {
        model.changeWork(on: session) { $0.place = place }
    }

    private var placeName: String {
        switch place {
        case .folder(let path): name(of: path)
        case .nowhere: "No start folder"
        case nil: "Choose a start folder"
        }
    }

    private func name(of path: String) -> String { Folder(path: path, isRepository: false).name }

    // MARK: Ticket

    private var ticket: some View {
        HStack(spacing: 6) {
            Button {
                isChoosingTicket = true
            } label: {
                if let ticket = work.ticket {
                    Label("\(ticket.key)  \(ticket.title)", systemImage: "ticket")
                } else {
                    Label("Linear ticket", systemImage: "ticket").foregroundStyle(Theme.muted)
                }
            }
            .buttonStyle(.plain)
            .help("Start from a ticket in Linear")
            .popover(isPresented: $isChoosingTicket, arrowEdge: .top) {
                TicketPicker { ticket in
                    model.changeWork(on: session) { $0.ticket = ticket }
                    isChoosingTicket = false
                }
                .padding(14)
                .frame(width: 420)
            }
            if work.ticket != nil {
                Button("Remove the ticket", systemImage: "xmark.circle.fill") {
                    model.changeWork(on: session) { $0.ticket = nil }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .foregroundStyle(Theme.muted)
                .help("Remove the ticket")
            }
        }
    }
}

/// Types in a start folder that is not in the list.
private struct OtherFolder: View {
    let session: ServerSession
    let choose: (String) -> Void
    @State private var folder = ""
    @State private var keeps = true
    /// Return chooses from the list then, instead of using the folder.
    @State private var isChoosing = false
    @State private var isSaving = false
    @State private var failure: String?

    private var path: String { folder.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            FolderField(session: session, text: $folder, isChoosing: $isChoosing) { folder = $0 }
            Toggle("Keep it in the list of start folders", isOn: $keeps)
            if let failure { Text(failure).foregroundStyle(Theme.red) }
            HStack {
                Spacer()
                Button("Use this folder", action: use)
                    .buttonStyle(PrimaryButton())
                    .keyboardShortcut(.defaultAction)
                    .disabled(path.isEmpty || isChoosing || isSaving)
            }
        }
        .font(.system(size: 13))
        .padding(14)
        .frame(width: 420)
    }

    private func use() {
        let path = path
        guard keeps else { return choose(path) }
        isSaving = true
        Task {
            defer { isSaving = false }
            let edit = session.overview.settings.adding(startFolder: path)
            if case .failed(let problem) = await session.perform(.editSettings(edit)) {
                failure = problem.message
            } else {
                choose(path)
            }
        }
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
    let choose: (Ticket) -> Void
    @Environment(AppModel.self) private var model
    @State private var search = ""
    @State private var found: [Ticket] = []
    @State private var failure: String?

    private var isConnected: Bool {
        model.session?.overview.services[.linear]?.state == .connected
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if isConnected {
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
        .task(id: "\(search)-\(isConnected)") { await find() }
    }

    @ViewBuilder private var results: some View {
        if let failure {
            Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
        } else if !found.isEmpty {
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(found, id: \.id) { ticket in
                        RowButton(action: { choose(ticket) }) {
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
        guard isConnected, let session = model.session else { return }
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
