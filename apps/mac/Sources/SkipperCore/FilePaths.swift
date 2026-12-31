import Foundation

/// A file that someone named, such as `src/main.rs:12`.
public struct FileMention: Equatable, Sendable {
    /// Relative to the chat's folder.
    public let path: String
    public let line: Int?

    public init(path: String, line: Int? = nil) {
        self.path = path
        self.line = line
    }

    /// Nil when the file is outside the folder.
    public init?(_ text: String, in folder: String) {
        var (path, line) = Self.splitLine(text)
        if let url = URL(string: path), url.isFileURL { path = url.path }
        let root = folder.hasSuffix("/") ? folder : folder + "/"
        if path.hasPrefix(root) {
            path = String(path.dropFirst(root.count))
        } else if path.hasPrefix("/") || path.hasPrefix("~") {
            return nil
        }
        var parts: [Substring] = []
        for part in path.split(separator: "/") where part != "." {
            if part == ".." {
                if parts.popLast() == nil { return nil }
            } else {
                parts.append(part)
            }
        }
        if parts.isEmpty { return nil }
        self.init(path: parts.joined(separator: "/"), line: line)
    }

    /// Whether a piece of code in a message is the name of a file, and not something else.
    public static func looksLikeFile(_ text: String) -> Bool {
        let path = splitLine(text).path
        guard !path.contains(where: { $0.isWhitespace || "*()<>{}$|\"'=,;@".contains($0) }),
            !path.contains("://"), !path.hasPrefix("-"), !path.hasSuffix("/"),
            let name = path.split(separator: "/").last
        else { return false }
        if CodeLanguage.wholeNames.contains(String(name)) { return true }
        // A name such as `.rs` alone is a kind of file.
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return false }
        return CodeLanguage.knownExtensions.contains(name[name.index(after: dot)...].lowercased())
    }

    /// Takes off `:12`, `:12:5`, `#L12` and `#L12-L20`.
    private static func splitLine(_ text: String) -> (path: String, line: Int?) {
        if let hash = text.range(of: "#L", options: .backwards) {
            let digits = text[hash.upperBound...].prefix(while: \.isASCIIDigit)
            if let line = Int(digits) { return (String(text[..<hash.lowerBound]), line) }
        }
        var path = Substring(text)
        var line: Int?
        for _ in 0..<2 {
            guard let colon = path.lastIndex(of: ":") else { break }
            let digits = path[path.index(after: colon)...]
            guard !digits.isEmpty, digits.allSatisfy(\.isASCIIDigit), let number = Int(digits)
            else { break }
            line = number
            path = path[..<colon]
        }
        return (String(path), line)
    }
}

extension Character {
    fileprivate var isASCIIDigit: Bool { isASCII && isNumber }
}

/// The last part of a path.
public func fileName(_ path: String) -> String {
    path.split(separator: "/").last.map(String.init) ?? path
}
