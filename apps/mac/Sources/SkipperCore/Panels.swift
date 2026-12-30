import Foundation

/// What a panel can show. Terminals, changes and tasks join later.
public enum PanelContent: String, Codable, Sendable, Equatable {
    case chat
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
