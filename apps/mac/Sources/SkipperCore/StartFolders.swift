import SkipperProtocol

extension ServerSettings {
    /// The folders to choose from, with the usual one first.
    public var foldersToStartIn: [String] {
        let usual = [startFolder].compactMap(\.self)
        return usual + (startFolders ?? []).filter { $0 != startFolder }
    }

    /// Whether projects can have one too. Older servers would ignore it without a word.
    public var projectsHaveStartFolders: Bool { startFolders != nil }

    /// Adds a start folder. Servers from before there could be several only know one, which
    /// this replaces.
    public func adding(startFolder path: String) -> EditSettings {
        startFolders == nil ? .startFolder(path) : .addStartFolder(path)
    }
}

extension EditSettings {
    /// Makes this the folder that new chats usually start in.
    public static func startFolder(_ path: String) -> Self {
        EditSettings(
            startFolder: path, addStartFolder: nil, removeStartFolder: nil, defaultAgentId: nil,
            agentDefaults: nil)
    }

    public static func addStartFolder(_ path: String) -> Self {
        EditSettings(
            startFolder: nil, addStartFolder: path, removeStartFolder: nil, defaultAgentId: nil,
            agentDefaults: nil)
    }

    public static func removeStartFolder(_ path: String) -> Self {
        EditSettings(
            startFolder: nil, addStartFolder: nil, removeStartFolder: path, defaultAgentId: nil,
            agentDefaults: nil)
    }

    public static func defaultAgent(_ id: AgentId) -> Self {
        EditSettings(
            startFolder: nil, addStartFolder: nil, removeStartFolder: nil, defaultAgentId: id,
            agentDefaults: nil)
    }

    public static func agentDefaults(_ defaults: AgentDefaults) -> Self {
        EditSettings(
            startFolder: nil, addStartFolder: nil, removeStartFolder: nil, defaultAgentId: nil,
            agentDefaults: defaults)
    }
}
