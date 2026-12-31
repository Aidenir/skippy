import SkipperCore
import SkipperProtocol
import SwiftUI

/// Where new chats start, with which agent, and what agents may do without asking.
struct AgentSettings: View {
    let session: ServerSession
    @State private var folder = ""
    @State private var isChoosingFolder = false
    @State private var failure: String?

    private var settings: ServerSettings { session.overview.settings }

    var body: some View {
        ServerForm(session: session) {
            Group {
                Section {
                    ForEach(settings.foldersToStartIn, id: \.self) { row($0) }
                    HStack(alignment: .top) {
                        FolderField(
                            session: session, text: $folder, prompt: "Add a folder",
                            isNative: true, choose: add)
                        if session.server.isLocal {
                            Button("Choose…") { isChoosingFolder = true }
                        }
                    }
                } header: {
                    Text("Start Folders")
                } footer: {
                    note(
                        failure
                            ?? "You pick one of these for each new chat or trip. Skipper keeps a file named SKIPPER.md in each, which tells agents what the folder is about.",
                        isBad: failure != nil)
                }
                Section("Agents") {
                    Picker(
                        "Default agent",
                        selection: Binding {
                            session.defaultAgentId ?? ""
                        } set: { id in
                            save(.defaultAgent(id))
                        }
                    ) {
                        ForEach(session.agents, id: \.id) { Text($0.name).tag($0.id) }
                    }
                    ForEach(session.agents, id: \.id) {
                        AgentDefaultsRow(agent: $0, session: session, save: save)
                    }
                }
                let answers = session.overview.otherStandingAnswers
                if !answers.isEmpty {
                    Section("What You Allowed") {
                        StandingAnswerList(answers: answers, overview: session.overview) { answer in
                            perform(
                                .removeStandingAnswer(
                                    RemoveStandingAnswer(standingAnswerId: answer.id)))
                        }
                    }
                }
            }
            .disabled(session.status != .online)
        }
        .fileImporter(isPresented: $isChoosingFolder, allowedContentTypes: [.folder]) { result in
            if case .success(let url) = result { add(url.path(percentEncoded: false)) }
        }
    }

    private func row(_ path: String) -> some View {
        LabeledContent {
            if path == settings.startFolder {
                Text("Default")
            } else {
                Button("Make Default") { save(.startFolder(path)) }
            }
            // An older server knows only one folder, and always needs it.
            if settings.startFolders != nil {
                Button("Remove") { save(.removeStartFolder(path)) }
                    .help("Takes it off this list. Nothing in the folder changes.")
            }
        } label: {
            Text(Folder(path: path, isRepository: false).name)
            Text(path).textSelection(.enabled).lineLimit(1).truncationMode(.head)
        }
    }

    private func note(_ text: String, isBad: Bool) -> some View {
        Text(text).foregroundStyle(isBad ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func add(_ path: String) {
        // Folders that macOS names end with a slash.
        let path = path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
        folder = ""
        save(settings.adding(startFolder: path))
    }

    private func save(_ edit: EditSettings) { perform(.editSettings(edit)) }

    private func perform(_ command: Command) {
        Task {
            failure = nil
            if case .failed(let problem) = await session.perform(command) {
                failure = problem.message
            }
        }
    }
}

/// The model and effort that new chats with an agent begin with.
private struct AgentDefaultsRow: View {
    let agent: Agent
    let session: ServerSession
    let save: (EditSettings) -> Void
    @State private var options = AgentOptions(models: [], commands: [])

    var body: some View {
        LabeledContent {
            if options.models.isEmpty {
                Text("Uses its own model")
            } else {
                ModelMenu(
                    agentId: agent.id, options: options, settings: session.defaults(for: agent.id)
                ) { settings in
                    let defaults = AgentDefaults(agentId: agent.id, settings: settings)
                    save(.agentDefaults(defaults))
                }
            }
        } label: {
            Text(agent.name)
            if let version { Text(version) }
        }
        .task(id: session.status) {
            guard session.status == .online else { return }
            if case .success(let found) = await session.findOptions(for: agent.id) {
                options = found
            }
        }
    }

    private var version: String? {
        agent.version.map {
            $0.installed == $0.tested
                ? "Version \($0.installed)"
                : "Version \($0.installed). Skipper was tested with \($0.tested), and others usually work too."
        }
    }
}
