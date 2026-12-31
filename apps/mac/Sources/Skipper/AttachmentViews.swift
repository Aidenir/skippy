import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// A file by its name. While a message is being written it also shows the upload.
struct AttachmentChip: View {
    let attachment: Attachment
    var state = DraftAttachment.State.ready
    var remove: (() -> Void)?

    var body: some View {
        HStack(spacing: 6) {
            icon.frame(width: 14)
            Text(attachment.name).lineLimit(1).truncationMode(.middle).frame(maxWidth: 200)
            if let remove {
                Button("Remove \(attachment.name)", systemImage: "xmark", action: remove)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(Theme.muted)
            }
        }
        .font(.system(size: 12))
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(Theme.bubble, in: .rect(cornerRadius: 7))
        .help(help)
    }

    @ViewBuilder private var icon: some View {
        switch state {
        case .uploading: ProgressView().controlSize(.mini)
        case .failed: Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.red)
        case .ready:
            Image(systemName: attachment.isImage ? "photo" : "doc").foregroundStyle(Theme.muted)
        }
    }

    private var help: String {
        if case .failed(let reason) = state { return "Not uploaded. \(reason)" }
        return "\(attachment.name), \(Int64(attachment.sizeBytes).formatted(.byteCount(style: .file)))"
    }
}

/// The files of a sent message. Pictures show themselves.
struct AttachmentsView: View {
    let attachments: [Attachment]

    var body: some View {
        if !attachments.isEmpty {
            VStack(alignment: .trailing, spacing: 6) {
                ForEach(attachments, id: \.id) { attachment in
                    if attachment.isImage {
                        SentImage(attachment: attachment)
                    } else {
                        AttachmentChip(attachment: attachment)
                    }
                }
            }
        }
    }
}

private struct SentImage: View {
    let attachment: Attachment
    @Environment(AppModel.self) private var model
    @State private var image: NSImage?

    var body: some View {
        Group {
            if let image {
                Image(nsImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(
                        maxWidth: min(image.size.width, 320), maxHeight: min(image.size.height, 240),
                        alignment: .trailing
                    )
                    .clipShape(.rect(cornerRadius: 8))
                    .accessibilityLabel(attachment.name)
            } else {
                AttachmentChip(attachment: attachment)
            }
        }
        .task(id: attachment.id) {
            guard image == nil, let data = await model.session?.download(attachment) else { return }
            image = NSImage(data: data)
        }
    }
}

extension Attachment {
    fileprivate var isImage: Bool { mimeType.hasPrefix("image/") }
}

/// Changes a message that the agent has not read yet.
struct EditMessageView: View {
    let item: Item
    let message: UserMessage
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var text: String

    init(item: Item, message: UserMessage) {
        self.item = item
        self.message = message
        _text = State(initialValue: message.text)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Edit message").font(.system(size: 16, weight: .semibold))
            TextField("Message", text: $text, axis: .vertical)
                .lineLimit(4...16)
                .modifier(FieldBox())
            SheetButtons(action: "Save", isEnabled: !changed.isEmpty) {
                model.perform(
                    .editMessage(
                        EditMessage(
                            itemId: item.id, text: changed,
                            attachments: message.attachments.map(\.id))))
                dismiss()
            }
        }
        .padding(20)
        .frame(width: 520)
        .background(Theme.card)
    }

    private var changed: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
}

/// Copies text, and says so for a moment.
struct CopyButton: View {
    let text: String
    @State private var isDone = false

    var body: some View {
        Button(isDone ? "Copied" : "Copy", systemImage: isDone ? "checkmark" : "doc.on.doc") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            isDone = true
        }
        .buttonStyle(.plain)
        .font(.system(size: 12))
        .foregroundStyle(Theme.muted)
        .task(id: isDone) {
            guard isDone else { return }
            try? await Task.sleep(for: .seconds(1.5))
            isDone = false
        }
    }
}
