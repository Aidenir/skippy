import SkipperProtocol
import SwiftUI

struct FieldBox: ViewModifier {
    func body(content: Content) -> some View {
        content
            .textFieldStyle(.plain)
            .font(.system(size: 13))
            .padding(10)
            .background(Theme.panel, in: .rect(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.strongLine))
    }
}

struct NewChatView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var agentId = ""
    @State private var folder = ""
    @State private var message = ""
    @State private var failure: String?
    @State private var isCreating = false

    /// Folders that other chats work in, most recent first.
    private var folders: [String] {
        var seen: Set<String> = []
        return (model.session?.overview.chatsByActivity ?? []).map(\.folder)
            .filter { seen.insert($0).inserted }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New chat").font(.system(size: 16, weight: .semibold))
            VStack(alignment: .leading, spacing: 6) {
                Text("Folder on the server").font(.system(size: 12)).foregroundStyle(Theme.muted)
                HStack {
                    TextField("/path/to/the/project", text: $folder).modifier(FieldBox())
                    if folders.count > 1 {
                        Menu("Recent") {
                            ForEach(folders.prefix(10), id: \.self) { recent in
                                Button(recent) { folder = recent }
                            }
                        }
                        .fixedSize()
                    }
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                Text("What should it do?").font(.system(size: 12)).foregroundStyle(Theme.muted)
                TextField("Give it some work", text: $message, axis: .vertical)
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
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(SecondaryButton())
                    .keyboardShortcut(.cancelAction)
                Button("Start") { create() }
                    .buttonStyle(PrimaryButton())
                    .keyboardShortcut(.defaultAction)
                    .disabled(isCreating || folder.isEmpty || agentId.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 480)
        .background(Theme.card)
        .onAppear {
            folder = model.chat?.folder ?? folders.first ?? ""
            agentId = model.chat?.agentId ?? model.session?.agents.first?.id ?? ""
        }
    }

    private func create() {
        isCreating = true
        Task {
            failure = await model.createChat(
                agentId: agentId, folder: folder,
                message: message.trimmingCharacters(in: .whitespacesAndNewlines))
            isCreating = false
            if failure == nil { dismiss() }
        }
    }
}

struct RenameView: View {
    let chat: Chat
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var title = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Rename chat").font(.system(size: 16, weight: .semibold))
            TextField("Name", text: $title).modifier(FieldBox()).onSubmit(rename)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }
                    .buttonStyle(SecondaryButton())
                    .keyboardShortcut(.cancelAction)
                Button("Rename", action: rename)
                    .buttonStyle(PrimaryButton())
                    .disabled(name.isEmpty)
            }
        }
        .padding(20)
        .frame(width: 380)
        .background(Theme.card)
        .onAppear { title = chat.title }
    }

    private var name: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func rename() {
        guard !name.isEmpty else { return }
        model.perform(.renameChat(RenameChat(chatId: chat.id, title: name)))
        dismiss()
    }
}
