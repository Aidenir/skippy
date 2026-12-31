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
                    LabeledContent("Start folder") {
                        if let saved = settings.startFolder {
                            Text(saved).textSelection(.enabled).lineLimit(1).truncationMode(.head)
                        } else {
                            Text("None yet")
                        }
                    }
                    HStack(alignment: .top) {
                        FolderField(
                            session: session, text: $folder, prompt: "Type another folder",
                            isNative: true, choose: start)
                        if session.server.isLocal {
                            Button("Choose…") { isChoosingFolder = true }
                        }
                    }
                } header: {
                    Text("New Chats")
                } footer: {
                    note(
                        failure
                            ?? "New chats start in this folder on \(session.server.name). Agents can work outside it too.",
                        isBad: failure != nil)
                }
                Section("Agents") {
                    Picker(
                        "Default agent",
                        selection: Binding {
                            session.defaultAgentId ?? ""
                        } set: { id in
                            save(EditSettings(startFolder: nil, defaultAgentId: id, agentDefaults: nil))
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
            if case .success(let url) = result { start(in: url.path(percentEncoded: false)) }
        }
    }

    private func note(_ text: String, isBad: Bool) -> some View {
        Text(text).foregroundStyle(isBad ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func start(in path: String) {
        // Folders that macOS names end with a slash.
        let path = path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
        folder = ""
        save(EditSettings(startFolder: path, defaultAgentId: nil, agentDefaults: nil))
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
                    save(EditSettings(startFolder: nil, defaultAgentId: nil, agentDefaults: defaults))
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
