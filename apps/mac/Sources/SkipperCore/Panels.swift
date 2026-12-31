import Foundation
import SkipperProtocol

/// What a panel can show.
public enum PanelContent: RawRepresentable, Codable, Sendable, Hashable {
    case chat
    case terminal(TerminalId)
    /// The list of the files in the chat's folder.
    case files
    /// Its path in the chat's folder.
    case file(String)
    /// What changed in the code.
    case changes(ChangesSource)

    private static let terminalPrefix = "terminal:"
    private static let filePrefix = "file:"
    private static let worktreePrefix = "changes-worktree:"
    private static let pullRequestPrefix = "changes-pull-request:"

    /// The way a saved layout writes it.
    public var rawValue: String {
        switch self {
        case .chat: "chat"
        case .terminal(let id): Self.terminalPrefix + id
        case .files: "files"
        case .file(let path): Self.filePrefix + path
        case .changes(.worktree(let id)): Self.worktreePrefix + id
        case .changes(.pullRequest(let id)): Self.pullRequestPrefix + id
        }
    }

    public init?(rawValue: String) {
        if rawValue == "chat" {
            self = .chat
        } else if rawValue == "files" {
            self = .files
        } else if rawValue.hasPrefix(Self.filePrefix) {
            self = .file(String(rawValue.dropFirst(Self.filePrefix.count)))
        } else if rawValue.hasPrefix(Self.worktreePrefix) {
            self = .changes(.worktree(String(rawValue.dropFirst(Self.worktreePrefix.count))))
        } else if rawValue.hasPrefix(Self.pullRequestPrefix) {
            self = .changes(
                .pullRequest(String(rawValue.dropFirst(Self.pullRequestPrefix.count))))
        } else if rawValue.hasPrefix(Self.terminalPrefix) {
            self = .terminal(String(rawValue.dropFirst(Self.terminalPrefix.count)))
        } else {
            return nil
        }
    }

    public var isTerminal: Bool {
        if case .terminal = self { true } else { false }
    }

    /// Also the changes, which open beside files.
    public var isFile: Bool {
        switch self {
        case .files, .file, .changes: true
        case .chat, .terminal: false
        }
    }
}

/// The layout of a chat's window: splits that hold tabs.
public indirect enum PanelNode: Codable, Sendable, Equatable {
    case tabs([PanelContent], selected: Int)
    case split(Axis, [Child])

    public enum Axis: String, Codable, Sendable {
        case horizontal, vertical
    }

    public struct Child: Codable, Sendable, Equatable {
        public var node: PanelNode
        /// Share of the space, relative to the other children.
        public var weight: Double

        public init(_ node: PanelNode, weight: Double = 1) {
            self.node = node
            self.weight = weight
        }
    }

    public static let standard = PanelNode.tabs([.chat], selected: 0)

    /// The sizes of a split's children. Weights that make no sense count as equal.
    public static func sizes(of children: [Child], in length: Double, gap: Double) -> [Double] {
        guard !children.isEmpty else { return [] }
        let space = max(0, length - gap * Double(children.count - 1))
        let weights = children.map { $0.weight.isFinite ? max(0, $0.weight) : 0 }
        let total = weights.reduce(0, +)
        guard total > 0 else {
            return children.map { _ in space / Double(children.count) }
        }
        return weights.map { space * $0 / total }
    }
}

// MARK: Changing a layout

extension PanelNode {
    /// Everything in it, whether its tab is in front or not.
    public var contents: [PanelContent] {
        switch self {
        case .tabs(let contents, _): contents
        case .split(_, let children): children.flatMap(\.node.contents)
        }
    }

    /// What is on screen: the front tab of every panel.
    public var front: [PanelContent] {
        switch self {
        case .tabs(let contents, let selected):
            contents.indices.contains(selected) ? [contents[selected]] : []
        case .split(_, let children): children.flatMap(\.node.front)
        }
    }

    /// The terminal whose tab is in front.
    public var frontTerminal: TerminalId? {
        front.lazy.compactMap { if case .terminal(let id) = $0 { id } else { nil } }.first
    }

    /// The file that the keyboard works in. When it works in something else, that is the only
    /// file in front, because with two of them nobody can tell which one is meant.
    public func frontFile(focused: PanelContent?) -> String? {
        if let focused, case .file(let path) = panel(with: focused)?.front { return path }
        let files = front.compactMap { if case .file(let path) = $0 { path } else { nil } }
        return files.count == 1 ? files.first : nil
    }

    /// Brings a tab to the front.
    public func selecting(_ content: PanelContent) -> PanelNode {
        switch self {
        case .tabs(let contents, let selected):
            .tabs(contents, selected: contents.firstIndex(of: content) ?? selected)
        case .split(let axis, let children):
            .split(axis, children.map { Child($0.node.selecting(content), weight: $0.weight) })
        }
    }

    /// Adds a terminal beside the ones already there, or below everything else.
    public func adding(terminal id: TerminalId) -> PanelNode {
        adding(.terminal(id), to: \.isTerminal, or: .vertical, weight: 2)
    }

    /// Adds a file, the list of them, or changes, beside those already there, or right of everything else.
    public func adding(file content: PanelContent) -> PanelNode {
        adding(content, to: \.isFile, or: .horizontal, weight: 1)
    }

    /// The weight is that of what is already there.
    private func adding(
        _ content: PanelContent, to isAlike: (PanelContent) -> Bool, or axis: Axis, weight: Double
    ) -> PanelNode {
        if contents.contains(content) { return selecting(content) }
        if let added = adding(content, to: isAlike) { return added }
        let new = Child(.tabs([content], selected: 0), weight: 1)
        return .split(axis, [Child(self, weight: weight), new])
    }

    private func adding(
        _ content: PanelContent, to isAlike: (PanelContent) -> Bool
    ) -> PanelNode? {
        switch self {
        case .tabs(let contents, _):
            guard contents.contains(where: isAlike) else { return nil }
            return .tabs(contents + [content], selected: contents.count)
        case .split(let axis, var children):
            for index in children.indices {
                if let added = children[index].node.adding(content, to: isAlike) {
                    children[index].node = added
                    return .split(axis, children)
                }
            }
            return nil
        }
    }

    /// Leaves out what is gone, and panels that have nothing left in them.
    public func keeping(_ isKept: (PanelContent) -> Bool) -> PanelNode {
        kept(isKept) ?? .standard
    }

    private func kept(_ isKept: (PanelContent) -> Bool) -> PanelNode? {
        switch self {
        case .tabs(let contents, let selected):
            let left = contents.filter(isKept)
            if left.isEmpty { return nil }
            // The tab in front stays there. If it is gone, the one before it takes its place.
            let before = contents.prefix(max(0, selected)).filter(isKept).count
            let isFrontKept = contents.indices.contains(selected) && isKept(contents[selected])
            return .tabs(left, selected: isFrontKept ? before : max(0, before - 1))
        case .split(let axis, let children):
            let left = children.compactMap { child in
                child.node.kept(isKept).map { Child($0, weight: child.weight) }
            }
            return left.count > 1 ? .split(axis, left) : left.first?.node
        }
    }
}
