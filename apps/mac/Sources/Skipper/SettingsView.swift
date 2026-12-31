import SkipperCore
import SkipperProtocol
import SwiftUI

/// The pages of the settings window. A new page needs a case here and a view of its own.
enum SettingsPage: String, CaseIterable, Identifiable {
    case general, shortcuts, connections, server

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: "General"
        case .shortcuts: "Shortcuts"
        case .connections: "Linear and GitHub"
        case .server: "Server"
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .shortcuts: "keyboard"
        case .connections: "link"
        case .server: "server.rack"
        }
    }

    @MainActor @ViewBuilder func content(for session: ServerSession) -> some View {
        switch self {
        case .general: GeneralSettings(session: session)
        case .shortcuts: ShortcutsView()
        case .connections: ConnectionsView(session: session)
        case .server: ServerSettingsView(session: session)
        }
    }
}

struct SettingsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        TabView(selection: $model.settingsPage) {
            ForEach(SettingsPage.allCases) { page in
                content(page)
                    .tabItem { Label(page.title, systemImage: page.symbol) }
                    .tag(page)
            }
        }
        .frame(width: 620, height: 520)
        .background(Theme.backdrop)
        .foregroundStyle(Theme.text)
        .tint(Theme.blue)
    }

    @ViewBuilder private func content(_ page: SettingsPage) -> some View {
        if let session = model.session {
            VStack(spacing: 0) {
                if model.sessions.count > 1 { servers(session) }
                // Each server has its own settings, so nothing typed for one stays for another.
                page.content(for: session).id(session.server.id)
            }
        } else {
            Text("Connect to a server first.").foregroundStyle(Theme.muted)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func servers(_ session: ServerSession) -> some View {
        Picker(
            "Settings for",
            selection: Binding {
                session.server.id
            } set: { id in
                if let other = model.sessions.first(where: { $0.server.id == id }) {
                    model.select(other.server)
                }
            }
        ) {
            ForEach(model.sessions, id: \.server.id) { Text($0.server.name).tag($0.server.id) }
        }
        .fixedSize()
        .padding(.top, 16)
        // Another server would close the form that is open, with what was typed in it.
        .disabled(model.sheet != nil)
    }
}

/// Where new chats start, and with which agent.
private struct GeneralSettings: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @State private var folder = ""
    @State private var failure: String?

    private var settings: ServerSettings { session.overview.settings }

    var body: some View {
        ListPage(isEmpty: false, emptyText: "") {
            Group { onServer }.disabled(session.status != .online)
            CardBox { LookSettings(preferences: model.preferences) }
            CardBox { NotificationSettings(model: model, preferences: model.preferences) }
        }
        .onAppear { folder = settings.startFolder ?? "" }
    }

    @ViewBuilder private var onServer: some View {
        CardBox {
            Text("Start folder").font(.system(size: 14, weight: .semibold))
            Text(
                "New chats start in this folder on \(session.server.name). Agents can work outside it too."
            )
            .font(.system(size: 13)).foregroundStyle(Theme.muted)
            .fixedSize(horizontal: false, vertical: true)
            FolderField(session: session, text: $folder) { path in
                save(EditSettings(startFolder: path, defaultAgentId: nil, agentDefaults: nil))
            }
            if let failure {
                Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
            } else if let saved = settings.startFolder {
                Text("Now: \(saved)").font(.system(size: 12)).foregroundStyle(Theme.muted)
                    .textSelection(.enabled)
            }
        }
        CardBox {
            Text("Default agent").font(.system(size: 14, weight: .semibold))
            Picker(
                "New chats and projects use",
                selection: Binding {
                    session.defaultAgentId ?? ""
                } set: { id in
                    save(EditSettings(startFolder: nil, defaultAgentId: id, agentDefaults: nil))
                }
            ) {
                ForEach(session.agents, id: \.id) { Text($0.name).tag($0.id) }
            }
            .fixedSize()
            ForEach(session.agents, id: \.id) { AgentDefaultsRow(agent: $0, session: session, save: save) }
        }
        let answers = session.overview.otherStandingAnswers
        if !answers.isEmpty {
            CardBox {
                Text("What you allowed").font(.system(size: 14, weight: .semibold))
                StandingAnswerList(answers: answers, overview: session.overview) { answer in
                    perform(
                        .removeStandingAnswer(
                            RemoveStandingAnswer(standingAnswerId: answer.id)))
                }
            }
        }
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

/// How the app looks and what Return does, on this Mac only.
private struct LookSettings: View {
    @Bindable var preferences: Preferences

    var body: some View {
        Text("On this Mac").font(.system(size: 14, weight: .semibold))
        Picker("Appearance", selection: $preferences.look) {
            ForEach(Look.allCases) { Text($0.title).tag($0) }
        }
        .fixedSize()
        Picker("In the message box, Return", selection: $preferences.returnStartsLine) {
            Text("Sends the message").tag(false)
            Text("Starts a new line, and ⌘Return sends").tag(true)
        }
        .fixedSize()
    }
}

/// What this Mac tells the user about chats that are not on screen.
private struct NotificationSettings: View {
    let model: AppModel
    @Bindable var preferences: Preferences

    var body: some View {
        Text("Notifications on this Mac").font(.system(size: 14, weight: .semibold))
        Toggle("Tell me when an agent is done or needs me", isOn: $preferences.notifies)
            .onChange(of: preferences.notifies) { _, isOn in
                if isOn { model.notifications.askForPermission() }
            }
        Toggle("Play a sound", isOn: $preferences.playsSound).disabled(!preferences.notifies)
    }
}

/// The model and effort that new chats with an agent begin with.
private struct AgentDefaultsRow: View {
    let agent: Agent
    let session: ServerSession
    let save: (EditSettings) -> Void
    @State private var options = AgentOptions(models: [], commands: [])

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            defaults
            if let version { Text(version).font(.system(size: 12)).foregroundStyle(Theme.muted) }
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

    private var defaults: some View {
        HStack(spacing: 8) {
            Circle().fill(Theme.agent(agent.id)).frame(width: 7, height: 7)
            Text(agent.name)
            if options.models.isEmpty {
                Text("Uses its own model").foregroundStyle(Theme.muted)
            } else {
                ModelMenu(agentId: agent.id, options: options, settings: session.defaults(for: agent.id)) { settings in
                    let defaults = AgentDefaults(agentId: agent.id, settings: settings)
                    save(EditSettings(startFolder: nil, defaultAgentId: nil, agentDefaults: defaults))
                }
            }
        }
        .font(.system(size: 13))
    }
}

/// The server itself, and the devices that can use it.
private struct ServerSettingsView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var name = ""
    @FocusState private var isNaming: Bool
    @State private var devices: [Device] = []
    @State private var failure: String?
    @State private var confirmation: Confirmation?

    var body: some View {
        ListPage(isEmpty: false, emptyText: "") {
            CardBox {
                FieldLabel(text: "Name, on this Mac only")
                TextField("Name", text: $name)
                    .modifier(FieldBox())
                    .focused($isNaming)
                    .onSubmit(rename)
                    .onChange(of: isNaming) { if !isNaming { rename() } }
                    .onAppear { name = session.server.name }
                    .onChange(of: session.server.name) { name = session.server.name }
                line("Address", session.server.address)
                if let version = session.serverVersion { line("Version", version) }
                // On a Mac the server comes with the app and is updated with it.
                if !session.server.isLocal { ServerUpdate(session: session) }
                HStack(spacing: 8) {
                    Button("Add another server…") {
                        AppAction.addServer.run(in: model)
                        openWindow(id: "main")
                    }
                    .buttonStyle(SecondaryButton())
                    Button("Remove from this Mac…") {
                        confirmation = model.removal(of: session)
                    }
                    .buttonStyle(SecondaryButton())
                }
            }
            CardBox {
                Text("Paired devices").font(.system(size: 14, weight: .semibold))
                Text("These can use everything on this server.")
                    .font(.system(size: 13)).foregroundStyle(Theme.muted)
                ForEach(devices, id: \.id) { row($0) }
                if let failure {
                    Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
                }
            }
        }
        .task(id: session.status) { await load() }
        .confirming($confirmation)
    }

    private func rename() {
        model.rename(session, to: name)
        // An empty name is not taken, so the field shows the old one again.
        name = session.server.name
    }

    private func line(_ name: String, _ value: String) -> some View {
        HStack(spacing: 8) {
            Text(name).foregroundStyle(Theme.muted)
            Text(value).textSelection(.enabled)
        }
        .font(.system(size: 13))
    }

    private func row(_ device: Device) -> some View {
        HStack(spacing: 8) {
            Text(device.name)
            Text(device.isThisDevice ? "This Mac" : "Paired \(device.pairedAt.day)")
                .foregroundStyle(Theme.muted)
            Spacer(minLength: 8)
            // This Mac leaves with "Remove from this Mac" instead.
            if !device.isThisDevice {
                Button("Remove…") { confirmRemoval(of: device) }.buttonStyle(.link)
            }
        }
        .font(.system(size: 13))
    }

    private func confirmRemoval(of device: Device) {
        confirmation = Confirmation(
            title: "Remove “\(device.name)”?",
            message: "It is disconnected at once. To get back in, it has to be paired again.",
            button: "Remove"
        ) {
            Task {
                let command = Command.removeDevice(RemoveDevice(deviceId: device.id))
                if case .failed(let problem) = await session.perform(command) {
                    failure = problem.message
                } else {
                    await load()
                }
            }
        }
    }

    private func load() async {
        guard session.status == .online else { return }
        switch await session.findDevices() {
        case .success(let found):
            devices = found.sorted { ($0.pairedAt, $0.id) < ($1.pairedAt, $1.id) }
            failure = nil
        case .failure(let problem): failure = problem.message
        }
    }
}

/// Updates a server that runs on another computer.
private struct ServerUpdate: View {
    let session: ServerSession
    @State private var isAsking = false
    /// The version that ran when the update began. It is over once another one answers.
    @State private var updating: String?
    /// The server answered again after its restart.
    @State private var isBack = false
    @State private var failure: String?

    var body: some View {
        HStack(spacing: 8) {
            Button(isAsking ? "Looking for an update…" : "Update the server") { update() }
                .buttonStyle(SecondaryButton())
                .disabled(isAsking || session.status != .online)
            if let note { Text(note).foregroundStyle(Theme.muted) }
        }
        .font(.system(size: 13))
        .fixedSize(horizontal: false, vertical: true)
        .onChange(of: session.status) {
            if updating != nil, session.status == .online { isBack = true }
        }
    }

    private var note: String? {
        guard let updating else { return failure }
        if session.status == .online, session.serverVersion != updating { return "Updated." }
        // The server puts the old version back when the new one does not start.
        return isBack
            ? "The new version did not start, so the old one is back. The server’s log says why."
            : "Restarting with the new version. Agents work on during that."
    }

    private func update() {
        let version = session.serverVersion
        (isAsking, updating, isBack, failure) = (true, nil, false, nil)
        Task {
            // Such as that there is nothing newer.
            switch await session.perform(.updateServer) {
            case .failed(let problem): failure = problem.message
            default: updating = version
            }
            isAsking = false
        }
    }
}

extension Timestamp {
    fileprivate var day: String {
        Date(timeIntervalSince1970: Double(self) / 1000).formatted(date: .abbreviated, time: .omitted)
    }
}

extension View {
    /// Asks before something is lost or stopped.
    func confirming(_ confirmation: Binding<Confirmation?>) -> some View {
        confirmationDialog(
            confirmation.wrappedValue?.title ?? "",
            isPresented: Binding {
                confirmation.wrappedValue != nil
            } set: {
                if !$0 { confirmation.wrappedValue = nil }
            }, presenting: confirmation.wrappedValue
        ) { confirmation in
            Button(
                confirmation.button, role: confirmation.isDestructive ? .destructive : nil,
                action: confirmation.run)
        } message: {
            Text($0.message)
        }
    }
}
