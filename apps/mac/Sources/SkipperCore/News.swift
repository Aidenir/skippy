import SkipperProtocol

/// Something that happened while the user may be looking elsewhere.
public struct News: Sendable, Equatable {
    public enum Kind: Sendable, Equatable {
        case finished, needsYou, failed
    }

    public enum Place: Sendable, Equatable {
        case chat(ChatId)
        case needsYou
    }

    public let kind: Kind
    public let place: Place
    /// The chat or project it is about.
    public let title: String
    public let text: String
}

extension Overview {
    /// What a change means to the user. Has to be asked before the change is applied.
    public func news(in change: Change) -> News? {
        switch change {
        case .chat(let chat):
            guard !chat.archived, let old = chats[chat.id], old.status != chat.status
            else { return nil }
            switch chat.status {
            case .needsYou: return news(.needsYou, "The agent needs you", in: chat)
            case .failed: return news(.failed, "The agent stopped and can’t go on by itself", in: chat)
            case .idle, .working: return nil
            }
        case .turn(let turn):
            // Tasks report to their project's chat, and what an agent starts by itself is not news.
            guard turn.end?.reason == .finished, turn.startedBy == .message,
                runningTurns[turn.id] != nil,
                let chat = chats[turn.chatId], !chat.archived, chat.taskId == nil
            else { return nil }
            return news(.finished, "The agent is done", in: chat)
        case .decision(let decision):
            guard decision.state == .open, openDecisions[decision.id] == nil else { return nil }
            return News(
                kind: .needsYou, place: .needsYou,
                title: decision.projectId.flatMap { projects[$0]?.name } ?? "Skipper",
                text: decision.text)
        default: return nil
        }
    }

    private func news(_ kind: News.Kind, _ text: String, in chat: Chat) -> News {
        News(kind: kind, place: .chat(chat.id), title: name(of: chat), text: text)
    }
}
