import SkipperCore
import SkipperProtocol
import SwiftUI

/// The server itself, and the devices that can use it.
struct ServerSettingsView: View {
    let session: ServerSession
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var name = ""
    @FocusState private var isNaming: Bool
    @State private var devices: [Device] = []
    @State private var failure: String?
    @State private var confirmation: Confirmation?

    var body: some View {
        ServerForm(session: session) {
            Section {
                TextField("Name on this Mac", text: $name)
                    .focused($isNaming)
                    .onSubmit(rename)
                    .onChange(of: isNaming) { if !isNaming { rename() } }
                    .onAppear { name = session.server.name }
                    .onChange(of: session.server.name) { name = session.server.name }
                LabeledContent("Address") {
                    Text(session.server.address).textSelection(.enabled)
                }
                if let version = session.serverVersion {
                    LabeledContent("Version") { Text(version).textSelection(.enabled) }
                }
                // On a Mac the server comes with the app and is updated with it.
                if !session.server.isLocal { ServerUpdate(session: session) }
            }
            Section {
                ForEach(devices, id: \.id) { row($0) }
                if let failure { Text(failure).foregroundStyle(.red) }
            } header: {
                Text("Paired Devices")
                Text("These can use everything on this server.")
            }
            Section {
                HStack {
                    Spacer()
                    Button("Remove from This Mac…") { confirmation = model.removal(of: session) }
                    Button("Add Another Server…") {
                        AppAction.addServer.run(in: model)
                        openWindow(id: "main")
                    }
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

    private func row(_ device: Device) -> some View {
        LabeledContent {
            // This Mac leaves with "Remove from This Mac" instead.
            if device.isThisDevice {
                Text("This Mac")
            } else {
                Button("Remove…") { confirmRemoval(of: device) }
            }
        } label: {
            Text(device.name)
            Text("Paired \(device.pairedAt.day)")
        }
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
        LabeledContent {
            Button(isAsking ? "Looking…" : "Update Now") { update() }
                .disabled(isAsking || session.status != .online)
        } label: {
            Text("Updates")
            if let note { Text(note) }
        }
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
