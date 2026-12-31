import SkipperCore
import SkipperProtocol
import SwiftUI

/// The pages of the settings window. A new page needs a case here and a view of its own.
enum SettingsPage: String, CaseIterable, Identifiable {
    case general, agents, connections, server, shortcuts

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: "General"
        case .agents: "Agents"
        case .connections: "Linear and GitHub"
        case .server: "Server"
        case .shortcuts: "Shortcuts"
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .agents: "sparkles"
        case .connections: "link"
        case .server: "server.rack"
        case .shortcuts: "keyboard"
        }
    }
}

/// Looks like the settings of other Mac apps: macOS draws the forms, in its own colors.
struct SettingsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        TabView(selection: $model.settingsPage) {
            ForEach(SettingsPage.allCases) { page in
                content(page)
                    // As tall as what is on the page, like other settings windows.
                    .frame(width: 560)
                    .frame(maxHeight: 620)
                    .fixedSize(horizontal: false, vertical: true)
                    .tabItem { Label(page.title, systemImage: page.symbol) }
                    .tag(page)
            }
        }
    }

    @ViewBuilder private func content(_ page: SettingsPage) -> some View {
        switch page {
        case .general: GeneralSettings(preferences: model.preferences)
        case .shortcuts: ShortcutsView()
        case .agents: ofServer { AgentSettings(session: $0) }
        case .connections: ofServer { ConnectionsView(session: $0) }
        case .server: ofServer { ServerSettingsView(session: $0) }
        }
    }

    /// Settings that a server keeps, so each server has its own.
    @ViewBuilder private func ofServer(
        @ViewBuilder _ page: (ServerSession) -> some View
    ) -> some View {
        if let session = model.session {
            // Nothing typed for one server stays for another. The stack keeps that identity from
            // the tabs, which would all take the title of one page.
            VStack(spacing: 0) { page(session).id(session.server.id) }
        } else {
            ContentUnavailableView(
                "No Server", systemImage: "server.rack",
                description: Text("Connect to a server first.")
            )
            .frame(height: 240)
        }
    }
}

/// A page about one server, which can be changed at the top when there are more.
struct ServerForm<Content: View>: View {
    let session: ServerSession
    @ViewBuilder let content: Content
    @Environment(AppModel.self) private var model

    var body: some View {
        Form {
            if model.sessions.count > 1 { picker }
            content
        }
        .formStyle(.grouped)
    }

    private var picker: some View {
        Section {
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
            // Another server would close the form that is open, with what was typed in it.
            .disabled(model.sheet != nil)
        }
    }
}

/// What belongs to this Mac: how the app looks, what Return does, and notifications.
private struct GeneralSettings: View {
    @Bindable var preferences: Preferences
    @Environment(AppModel.self) private var model

    var body: some View {
        Form {
            Section {
                Picker("Appearance", selection: $preferences.look) {
                    ForEach(Look.allCases) { Text($0.title).tag($0) }
                }
            }
            Section("Message Box") {
                Picker("Press Return to", selection: $preferences.returnStartsLine) {
                    Text("Send the message").tag(false)
                    Text("Start a new line").tag(true)
                }
                LabeledContent("Always sends", value: "⌘↩")
            }
            Section("Notifications") {
                Toggle("When an agent is done or needs you", isOn: $preferences.notifies)
                    .onChange(of: preferences.notifies) { _, isOn in
                        if isOn { model.notifications.askForPermission() }
                    }
                Toggle("Play a sound", isOn: $preferences.playsSound)
                    .disabled(!preferences.notifies)
            }
        }
        .formStyle(.grouped)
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
