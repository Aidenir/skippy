import SkipperProtocol

/// The word at the cursor that a list can complete: a file or repository after @, or a command after /.
public struct Completion: Equatable, Sendable {
    public enum Kind: Sendable { case file, command }

    public let kind: Kind
    /// What was typed after the mark.
    public let query: String
    /// The word with its mark.
    public let range: Range<String.Index>

    /// Nil when the cursor is not at the end of such a word.
    public init?(in text: String, at cursor: String.Index) {
        let before = text[..<cursor]
        let start = before.lastIndex(where: \.isWhitespace).map(text.index(after:)) ?? text.startIndex
        let word = text[start..<cursor]
        switch word.first {
        case "@": kind = .file
        // Commands only work at the start. A path such as /usr/bin is not one.
        case "/" where start == text.startIndex && !word.dropFirst().contains("/"): kind = .command
        default: return nil
        }
        query = String(word.dropFirst())
        range = start..<cursor
    }

    /// A folder has no space after it, so that the user can go on inside it.
    public static func text(for file: FoundFile) -> String {
        file.isFolder ? "@\(file.path)/" : "@\(file.path) "
    }

    /// The whole path, because agents tell repositories with the same name apart by it.
    public static func text(for folder: Folder) -> String {
        folder.isRepository ? "@\(folder.path) " : "@\(folder.path)/"
    }
}
