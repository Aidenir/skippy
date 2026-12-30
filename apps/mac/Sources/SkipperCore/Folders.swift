import SkipperProtocol

extension Folder {
    public var name: String {
        path.split(separator: "/").last.map(String.init) ?? path
    }

    /// The folder it is in.
    public var parent: String {
        let parts = path.split(separator: "/")
        return "/" + parts.dropLast().joined(separator: "/")
    }
}

extension ServerSession {
    /// Folders on the server that match what the user has typed so far.
    public func findFolders(
        _ text: String, repositoriesOnly: Bool
    ) async -> Result<[Folder], SearchFailure> {
        let query = FindFoldersQuery(text: text, repositoriesOnly: repositoriesOnly, limit: 50)
        switch await ask(.findFolders(query)) {
        case .folders(let found): return .success(found.folders)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .success([])
        }
    }

    /// The devices that are paired with the server.
    public func findDevices() async -> Result<[Device], SearchFailure> {
        switch await ask(.devices) {
        case .devices(let found): return .success(found.devices)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .success([])
        }
    }

    /// The user's choice, or else the first agent the server has.
    public var defaultAgentId: AgentId? {
        let chosen = overview.settings.defaultAgentId
        return agents.first { $0.id == chosen }?.id ?? agents.first?.id
    }
}
