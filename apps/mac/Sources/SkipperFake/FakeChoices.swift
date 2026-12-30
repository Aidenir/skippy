import Foundation
import SkipperCore
import SkipperProtocol

/// What an agent offers, files that are sent along, and the user's lasting answers.
extension FakeServer {
    static func options(for agentId: AgentId) -> AgentOptions {
        let isClaude = agentId == "claude"
        return AgentOptions(
            models: [
                Model(
                    id: "large", name: isClaude ? "Large" : "Deep", description: "For hard work",
                    effortLevels: ["low", "medium", "high"], defaultEffort: "medium",
                    isDefault: true, supportsFast: true),
                Model(
                    id: "small", name: isClaude ? "Small" : "Quick",
                    description: "Faster, and uses less of the plan", effortLevels: [],
                    defaultEffort: nil, isDefault: false, supportsFast: false),
            ],
            commands: [
                AgentCommand(
                    name: "review", description: "Look for mistakes in the changes",
                    argumentHint: "[file]"),
                AgentCommand(
                    name: "compact", description: "Make room in the agent’s memory",
                    argumentHint: nil),
            ])
    }

    static func findFiles(_ query: FindFilesQuery) -> FoundFiles {
        let files = ["README.md", "package.json", "src/checkout.ts", "src/orders.ts"]
            .map { FoundFile(path: $0, isFolder: false) }
        let all = [FoundFile(path: "src", isFolder: true)] + files
        let found = all.filter {
            query.text.isEmpty || $0.path.localizedCaseInsensitiveContains(query.text)
        }
        return FoundFiles(files: Array(found.prefix(Int(query.limit))))
    }

    // MARK: Attachments

    func receive(_ upload: UploadAttachment) -> CommandOutcome {
        guard let part = Data(base64Encoded: upload.data),
            uploads[upload.attachment.id]?.data.count ?? 0 == Int(upload.offset)
        else { return Self.invalid("That part of the file does not fit.") }
        let data = (uploads[upload.attachment.id]?.data ?? Data()) + part
        uploads[upload.attachment.id] = (upload.attachment, data)
        return .done
    }

    func answer(_ query: AttachmentQuery) -> QueryOutcome {
        guard let data = uploads[query.attachmentId]?.data, Int(query.offset) <= data.count
        else { return .failed(Failure(reason: .notFound, message: "That file is gone.")) }
        let part = data.dropFirst(Int(query.offset)).prefix(1024 * 1024)
        return .attachment(AttachmentPart(data: Data(part).base64EncodedString()))
    }

    // MARK: Messages that wait

    func edit(_ edit: EditMessage) -> CommandOutcome {
        guard let (item, message) = waitingMessage(edit.itemId) else { return Self.alreadyRead }
        set(
            item.with(
                content: .userMessage(
                    UserMessage(
                        text: edit.text,
                        attachments: edit.attachments.compactMap { uploads[$0]?.attachment },
                        sender: message.sender, delivery: .waiting))))
        return .done
    }

    func remove(_ remove: RemoveMessage) -> CommandOutcome {
        guard let (item, _) = waitingMessage(remove.itemId) else { return Self.alreadyRead }
        removeItem(item)
        return .done
    }

    // MARK: Lasting answers

    func set(_ choice: SetStandingAnswer) -> CommandOutcome {
        give(choice.action, choice.place, allowed: choice.allowed, words: nil)
        return .done
    }

    @discardableResult
    func give(
        _ action: AskedFirst, _ place: AnswerPlace, allowed: Bool, words: UsersWords?
    ) -> StandingAnswer {
        let answer = StandingAnswer(
            id: UUID().uuidString, action: action, place: place, allowed: allowed, words: words,
            givenAt: now)
        standingAnswers[answer.id] = answer
        publish(.standingAnswer(answer))
        return answer
    }

    func remove(_ remove: RemoveStandingAnswer) -> CommandOutcome {
        guard standingAnswers.removeValue(forKey: remove.standingAnswerId) != nil else {
            return .failed(Failure(reason: .notFound, message: "That was already taken back."))
        }
        publish(
            .standingAnswerRemoved(
                StandingAnswerRemoved(standingAnswerId: remove.standingAnswerId)))
        return .done
    }

    private static func invalid(_ message: String) -> CommandOutcome {
        .failed(Failure(reason: .invalid, message: message))
    }

    private static let alreadyRead = CommandOutcome.failed(
        Failure(reason: .wrongState, message: "The agent has already read that message."))
}
