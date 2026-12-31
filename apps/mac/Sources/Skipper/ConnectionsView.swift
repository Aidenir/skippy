import SkipperCore
import SkipperProtocol
import SwiftUI

/// What the server connects to. Each server has its own sign-ins.
struct ConnectionsView: View {
    let session: ServerSession
    @State private var key = ""
    @State private var failure: String?
    @State private var confirmation: Confirmation?

    var body: some View {
        ServerForm(session: session) {
            Section {
                state("Linear", .linear)
                if let failure { Text(failure).foregroundStyle(.red) }
                if service(.linear)?.state == .connected {
                    HStack {
                        Spacer()
                        Button("Disconnect…") {
                            confirmation = Confirmation(
                                title: "Disconnect Linear?",
                                message: "The server forgets the key. \(ProjectWord.capitalMany) keep their tasks.",
                                button: "Disconnect"
                            ) { perform(.disconnectLinear) }
                        }
                    }
                } else {
                    SecureField("API key", text: $key, prompt: Text("Paste it here"))
                        .onSubmit(connect)
                    HStack {
                        Spacer()
                        Button("Connect", action: connect)
                            .disabled(key.isEmpty || session.status != .online)
                    }
                }
            } footer: {
                if service(.linear)?.state != .connected {
                    note(
                        "Skipper reads tickets and updates your own. Make a personal API key in Linear, under Settings, Security & access. The key stays on the server and is never sent back."
                    )
                }
            }
            Section {
                state("GitHub", .gitHub)
                if service(.gitHub)?.state != .connected {
                    LabeledContent("Sign in on the server with") {
                        Text("gh auth login").monospaced().textSelection(.enabled)
                    }
                }
            } footer: {
                if service(.gitHub)?.state != .connected {
                    note("Skipper uses GitHub’s own program, gh. Install it on the server first.")
                }
            }
        }
        .confirming($confirmation)
    }

    private func note(_ text: String) -> some View {
        Text(text).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading)
    }

    private func state(_ name: String, _ id: ServiceId) -> some View {
        let service = service(id)
        return LabeledContent {
            HStack(spacing: 6) {
                if service?.state == .connected {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                        .accessibilityHidden(true)
                }
                Text((service?.state ?? .unknown).summary)
            }
        } label: {
            Text(name)
            if let account = service?.account { Text(account) }
        }
    }

    private func service(_ id: ServiceId) -> Service? { session.overview.services[id] }

    private func connect() {
        let text = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        // The field is emptied at once, so that the key is not kept in the app.
        key = ""
        perform(.connectLinear(ConnectLinear(apiKey: text)))
    }

    private func perform(_ command: Command) {
        Task {
            failure = nil
            if case .failed(let problem) = await session.perform(command) {
                failure = problem.message
            }
        }
    }
}
