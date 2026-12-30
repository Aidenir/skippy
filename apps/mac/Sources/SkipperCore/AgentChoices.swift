import SkipperProtocol

extension AgentOptions {
    /// The chosen model, or else the one the agent uses by itself.
    public func model(for settings: ChatSettings) -> Model? {
        if let chosen = settings.model { return models.first { $0.id == chosen } }
        return models.first(where: \.isDefault)
    }

    /// Such as "Opus, high" or "Opus, high, fast". Nil when the agent has no models to choose from.
    public func summary(of settings: ChatSettings) -> String? {
        guard !models.isEmpty else { return nil }
        let model = model(for: settings)
        let name = model?.name ?? settings.model ?? "Default model"
        let isFast = settings.fast == true && model?.supportsFast == true
        return [name, settings.effort ?? model?.defaultEffort, isFast ? "fast" : nil]
            .compactMap(\.self).joined(separator: ", ")
    }

    /// The commands that match what was typed after the slash. Names that start with it go first.
    public func commands(matching text: String) -> [AgentCommand] {
        let text = text.lowercased()
        let starts = commands.filter { $0.name.lowercased().hasPrefix(text) }
        let contains = commands.filter {
            !$0.name.lowercased().hasPrefix(text) && $0.name.lowercased().contains(text)
        }
        return starts + contains
    }
}

extension ChatSettings {
    /// Another model may not have the same effort levels, or no fast mode.
    public func with(_ model: Model?) -> ChatSettings {
        let keepsEffort = effort.map { model?.effortLevels.contains($0) ?? false } ?? false
        return ChatSettings(
            model: model?.id, effort: keepsEffort ? effort : nil, planFirst: planFirst,
            fast: fast == true && model?.supportsFast == true)
    }

    public func with(effort: String?) -> ChatSettings {
        ChatSettings(model: model, effort: effort, planFirst: planFirst, fast: fast)
    }

    public func with(planFirst: Bool) -> ChatSettings {
        ChatSettings(model: model, effort: effort, planFirst: planFirst, fast: fast)
    }

    public func with(fast: Bool) -> ChatSettings {
        ChatSettings(model: model, effort: effort, planFirst: planFirst, fast: fast)
    }
}

extension ServerSession {
    /// The models and commands of an agent, with the commands that come with a chat's folder.
    public func findOptions(
        for agentId: AgentId, in chatId: ChatId? = nil
    ) async -> Result<AgentOptions, SearchFailure> {
        switch await ask(.agentOptions(AgentOptionsQuery(agentId: agentId, chatId: chatId))) {
        case .agentOptions(let options): return .success(options)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .success(AgentOptions(models: [], commands: []))
        }
    }

    /// Files in a chat's folder.
    public func findFiles(_ text: String, in chatId: ChatId) async -> [FoundFile] {
        let query = FindFilesQuery(chatId: chatId, text: text, limit: 30)
        guard case .files(let found) = await ask(.findFiles(query)) else { return [] }
        return found.files
    }

    /// What new chats with an agent begin with.
    public func defaults(for agentId: AgentId) -> ChatSettings {
        overview.settings.agentDefaults.first { $0.agentId == agentId }?.settings
            ?? ChatSettings(model: nil, effort: nil, planFirst: false, fast: false)
    }
}

extension ServerSession {
    public func name(ofAgent id: AgentId) -> String {
        agents.first { $0.id == id }?.name ?? id
    }
}
