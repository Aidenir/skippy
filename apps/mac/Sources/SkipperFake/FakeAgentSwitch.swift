import SkipperProtocol

extension FakeServer {
    func switchAgent(_ change: SwitchAgent) -> CommandOutcome {
        guard let chat = chats[change.chatId] else {
            return .failed(Failure(reason: .notFound, message: "That chat does not exist."))
        }
        guard Self.agents.contains(where: { $0.id == change.agentId }) else {
            return .failed(Failure(reason: .notFound, message: "That agent does not exist."))
        }
        let isSame = change.agentId == chat.agentId
        set(chat.with(agentId: chat.agentId, nextAgentId: isSame ? nil : change.agentId))
        let isRunning = turns.values.contains { $0.chatId == chat.id && $0.end == nil }
        if !isRunning {
            takeOver(in: chat.id)
        } else if change.interrupt, !isSame {
            _ = stop(chat.id)
        }
        return .done
    }

    /// Hands the chat to the agent that was chosen for it.
    func takeOver(in chatId: ChatId) {
        guard let chat = chats[chatId], let next = chat.nextAgentId else { return }
        set(chat.with(agentId: next, nextAgentId: nil))
        addItem(
            to: chatId, turnId: nil,
            .agentSwitch(
                AgentSwitch(
                    from: chat.agentId, to: next,
                    brief: "You take over a chat called “\(chat.title)”.")))
    }
}

extension Chat {
    fileprivate func with(agentId: AgentId, nextAgentId: AgentId?) -> Chat {
        Chat(
            id: id, projectId: projectId, taskId: taskId, title: title, agentId: agentId,
            nextAgentId: nextAgentId, settings: settings, folder: folder, status: status,
            archived: archived, context: context, createdAt: createdAt, updatedAt: updatedAt)
    }
}
