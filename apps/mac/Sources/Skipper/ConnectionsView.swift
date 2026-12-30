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
        ListPage(isEmpty: false, emptyText: "") {
            Text("These belong to \(session.server.name). Your other servers have their own.")
                .font(.system(size: 13)).foregroundStyle(Theme.muted)
            linear
            gitHub
        }
        .confirming($confirmation)
    }

    private var linear: some View {
        CardBox {
            heading("Linear", .linear)
            if let failure {
                Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
            }
            if service(.linear)?.state == .connected {
                Button("Disconnect…") {
                    confirmation = Confirmation(
                        title: "Disconnect Linear?",
                        message: "The server forgets the key. Projects keep their tasks.",
                        button: "Disconnect"
                    ) { perform(.disconnectLinear) }
                }
                .buttonStyle(SecondaryButton())
            } else {
                Text(
                    "Skipper reads tickets and updates your own. Make a personal API key in Linear, under Settings, Security & access. The key stays on the server and is never sent back."
                )
                .font(.system(size: 13)).foregroundStyle(Theme.muted)
                .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    SecureField("Linear API key", text: $key)
                        .modifier(FieldBox())
                        .onSubmit(connect)
                    Button("Connect", action: connect)
                        .buttonStyle(PrimaryButton())
                        .disabled(key.isEmpty || session.status != .online)
                }
            }
        }
    }

    private var gitHub: some View {
        CardBox {
            heading("GitHub", .gitHub)
            if service(.gitHub)?.state != .connected {
                Text("Skipper uses GitHub’s own program on the server. Install it, and sign in there with:")
                    .font(.system(size: 13)).foregroundStyle(Theme.muted)
                    .fixedSize(horizontal: false, vertical: true)
                Text("gh auth login")
                    .font(.system(size: 13, design: .monospaced))
                    .textSelection(.enabled)
            }
        }
    }

    private func heading(_ name: String, _ id: ServiceId) -> some View {
        let service = service(id)
        return HStack(spacing: 8) {
            Text(name).font(.system(size: 14, weight: .semibold))
            Spacer()
            if let account = service?.account { Text(account).foregroundStyle(Theme.muted) }
            Text((service?.state ?? .unknown).summary)
                .foregroundStyle(service?.state == .connected ? Theme.green : Theme.muted)
        }
        .font(.system(size: 13))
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
