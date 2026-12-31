import SkipperCore
import SkipperProtocol

/// The settings of the example server, and folders that only exist in this list.
extension FakeServer {
    private static let repositories = ["/work/images", "/work/new", "/work/search", "/work/shop"]
    private static let folders = [
        "/work", "/work/images/icons", "/work/images/photos", "/work/shop/docs", "/work/shop/src",
        "/work/shop/tests",
    ]

    func editSettings(_ edit: EditSettings) -> CommandOutcome {
        if let folder = edit.startFolder, !(Self.repositories + Self.folders).contains(folder) {
            return .failed(
                Failure(reason: .invalid, message: "\(folder) is not a folder on the server."))
        }
        settings = ServerSettings(
            startFolder: edit.startFolder ?? settings.startFolder,
            defaultAgentId: edit.defaultAgentId ?? settings.defaultAgentId,
            agentDefaults: settings.agentDefaults.filter {
                $0.agentId != edit.agentDefaults?.agentId
            } + [edit.agentDefaults].compactMap(\.self))
        publish(.settings(settings))
        return .done
    }

    /// A path lists what is in its folder. Other text looks for a name.
    func findFolders(_ query: FindFoldersQuery) -> QueryOutcome {
        let all =
            Self.repositories.map { Folder(path: $0, isRepository: true) }
            + Self.folders.map { Folder(path: $0, isRepository: false) }
        let found: [Folder]
        if query.text.hasPrefix("/") {
            let end = query.text.lastIndex(of: "/") ?? query.text.startIndex
            let parent = end == query.text.startIndex ? "/" : String(query.text[..<end])
            let name = query.text[query.text.index(after: end)...].lowercased()
            found = all.filter { $0.parent == parent && $0.name.lowercased().hasPrefix(name) }
        } else {
            let start = settings.startFolder ?? "/work"
            found = all.filter { folder in
                folder.path.hasPrefix(start + "/")
                    && (folder.isRepository || !query.repositoriesOnly)
                    && (query.text.isEmpty
                        || folder.name.lowercased().contains(query.text.lowercased()))
            }
        }
        return .folders(Folders(folders: Array(found.prefix(Int(query.limit)))))
    }
}
