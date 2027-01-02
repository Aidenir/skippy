import Foundation
import SkipperProtocol

/// Whether someone typed the address of a repository to copy, and not a folder on the server.
/// It can also be `owner/name` on GitHub.
public func isRepositoryAddress(_ text: String) -> Bool {
    let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.contains(where: \.isWhitespace) else { return false }
    for start in ["https://", "ssh://", "git@"] where text.hasPrefix(start) {
        return text.count > start.count
    }
    let parts = text.split(separator: "/", omittingEmptySubsequences: false)
    guard parts.count == 2 else { return false }
    return parts.allSatisfy { part in
        !part.isEmpty && part != "." && part != ".."
            && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "-_.".contains($0)) }
    }
}

extension ServerSession {
    /// Adds repositories to a project before anything that is sent after this.
    public func add(
        repositories folders: [String], to projectId: ProjectId,
        onFailure: @escaping @MainActor (String) -> Void
    ) {
        for folder in folders {
            let command = Command.addRepository(AddRepository(projectId: projectId, folder: folder))
            enqueue(CommandCall(id: UUID().uuidString, command: command)) { outcome in
                if case .failed(let failure) = outcome { onFailure(failure.message) }
            }
        }
    }

    /// Copies a repository to the server, which can take minutes, and answers with its folder.
    public func clone(_ address: String) async -> Result<String, SearchFailure> {
        let address = address.trimmingCharacters(in: .whitespacesAndNewlines)
        let command = Command.cloneRepository(CloneRepository(address: address, parent: nil))
        switch await perform(command) {
        case .repositoryCloned(let cloned): return .success(cloned.folder)
        case .failed(let failure): return .failure(SearchFailure(message: failure.message))
        default: return .failure(SearchFailure(message: "The server did not say where it is."))
        }
    }
}
