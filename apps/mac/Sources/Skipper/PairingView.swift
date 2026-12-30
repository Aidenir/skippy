import SkipperCore
import SkipperProtocol
import SwiftUI

struct PairingDraft: Equatable {
    var link = ""
}

/// Connects this Mac to a server with a link that the server made.
struct PairingView: View {
    @Environment(AppModel.self) private var model
    @State private var failure: String?
    @State private var task: Task<Void, Never>?

    private var text: Binding<String> {
        Binding {
            model.pairing?.link ?? ""
        } set: {
            model.pairing?.link = $0
            failure = nil
        }
    }

    private var link: PairingLink? { PairingLink(text.wrappedValue) }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Connect to a server").font(.system(size: 22, weight: .semibold))
                Text(
                    "Skipper’s server runs the agents, on this Mac or on another machine. Make a pairing link there and paste it here."
                )
                .font(.system(size: 14)).lineSpacing(3).foregroundStyle(Theme.muted)
            }
            VStack(alignment: .leading, spacing: 6) {
                Text("Pairing link").font(.system(size: 12)).foregroundStyle(Theme.muted)
                TextField("skipper://pair?…", text: text)
                    .modifier(FieldBox())
                    .onSubmit(pair)
                    .disabled(task != nil)
                hint
            }
            HStack(spacing: 10) {
                Button(task == nil ? "Pair" : "Pairing…", action: pair)
                    .buttonStyle(PrimaryButton())
                    .disabled(link == nil || task != nil)
                if task != nil || !model.sessions.isEmpty {
                    Button("Cancel", action: cancel)
                        .buttonStyle(SecondaryButton())
                        .keyboardShortcut(.cancelAction)
                }
                Spacer()
                Button("Look around with example data") {
                    Task { await model.openExample() }
                }
                .buttonStyle(.link)
                .font(.system(size: 13))
                .disabled(task != nil)
            }
        }
        .padding(28)
        .frame(width: 540)
        .background(Theme.card, in: .rect(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Theme.line))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.panel)
        .onDisappear { task?.cancel() }
    }

    @ViewBuilder private var hint: some View {
        Group {
            if let failure {
                Text(failure).foregroundStyle(Theme.red)
            } else if let link {
                // The link may come from somewhere else, so say where it leads.
                Text("This pairs with the server at **\(link.address)**. Only go on if it is yours.")
            } else if !text.wrappedValue.isEmpty {
                Text("This is not a complete pairing link.").foregroundStyle(Theme.red)
            } else {
                Text("A link works once, for five minutes.")
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(Theme.muted)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func pair() {
        guard let link, task == nil else { return }
        failure = nil
        task = Task {
            do {
                try await model.pair(with: link)
            } catch {
                if !Task.isCancelled { failure = describe(error) }
            }
            task = nil
        }
    }

    private func cancel() {
        if let task {
            task.cancel()
        } else {
            model.pairing = nil
        }
    }
}
