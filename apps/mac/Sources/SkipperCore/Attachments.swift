import Foundation
import SkipperProtocol

/// A file that goes with a message that is still being written.
public struct DraftAttachment: Identifiable, Equatable, Sendable {
    public enum State: Equatable, Sendable {
        case uploading
        case ready
        case failed(String)
    }

    public let attachment: Attachment
    public var state = State.uploading

    public var id: AttachmentId { attachment.id }

    public init(name: String, mimeType: String, data: Data) {
        attachment = Attachment(
            id: UUID().uuidString.lowercased(), name: name, mimeType: mimeType,
            sizeBytes: UInt64(data.count))
    }
}

/// What the user has written in a chat but not sent.
public struct Draft: Equatable, Sendable {
    /// The server refuses a message with more.
    public static let mostAttachments = 20

    public var text = ""
    public var attachments: [DraftAttachment] = []
    /// The folders of the repositories that were picked from the list after @.
    public var pickedRepositories: [String] = []

    public init() {}

    public var message: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// Waits for the uploads, and for the user to deal with one that failed.
    public var canBeSent: Bool {
        (!message.isEmpty || !attachments.isEmpty) && attachments.allSatisfy { $0.state == .ready }
    }

    /// The picked ones that the text still names.
    public var mentionedRepositories: [String] {
        pickedRepositories.filter { folder in
            text.ranges(of: "@\(folder)").contains { range in
                guard let next = text[range.upperBound...].first else { return true }
                return !next.isLetter && !next.isNumber && next != "-" && next != "_"
            }
        }
    }

    /// Puts back what could not be sent, before anything written since.
    public mutating func putBack(_ old: Draft) {
        text = [old.text, text].filter { !$0.isEmpty }.joined(separator: "\n")
        attachments = old.attachments + attachments
        pickedRepositories = old.pickedRepositories + pickedRepositories
    }
}

extension ServerSession {
    /// The most that the server takes for one file.
    public static let largestAttachment = 20 * 1024 * 1024
    private static let partSize = 1024 * 1024

    /// Returns what went wrong, if anything.
    public func upload(_ data: Data, as attachment: Attachment) async -> String? {
        var offset = 0
        repeat {
            if Task.isCancelled { return "Canceled." }
            let end = min(offset + Self.partSize, data.count)
            let part = data[(data.startIndex + offset)..<(data.startIndex + end)]
            let command = Command.uploadAttachment(
                UploadAttachment(
                    attachment: attachment, offset: UInt64(offset),
                    data: part.base64EncodedString()))
            if case .failed(let failure) = await perform(command) { return failure.message }
            offset = end
        } while offset < data.count
        return nil
    }

    /// Nil when the server no longer has it, or cannot be reached.
    public func download(_ attachment: Attachment) async -> Data? {
        guard attachment.sizeBytes <= Self.largestAttachment else { return nil }
        var data = Data()
        while data.count < Int(attachment.sizeBytes) {
            let query = AttachmentQuery(attachmentId: attachment.id, offset: UInt64(data.count))
            guard !Task.isCancelled, case .attachment(let part) = await ask(.attachment(query)),
                let more = Data(base64Encoded: part.data), !more.isEmpty
            else { return nil }
            data.append(more)
        }
        return data
    }
}
