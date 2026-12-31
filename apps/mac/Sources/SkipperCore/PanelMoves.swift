import Foundation

/// The rules for moving, splitting, resizing and closing panels. A panel is a group of tabs,
/// and is named by any of the tabs in it, because each thing is in a layout only once.
extension PanelNode {
    public enum Side: String, CaseIterable, Sendable {
        case left, right, up, down

        public var axis: Axis { self == .left || self == .right ? .horizontal : .vertical }
        var isFirst: Bool { self == .left || self == .up }
    }

    /// Where something that is dragged lands.
    public enum Target: Equatable, Sendable {
        /// Among the tabs of a panel, before the tab with this number.
        case tabs(of: PanelContent, at: Int)
        /// In a new panel beside this one.
        case side(Side, of: PanelContent)
    }

    /// A panel with its place, as shares of the whole.
    public struct Panel: Equatable, Sendable {
        public let tabs: [PanelContent]
        public let selected: Int
        public let x, y, width, height: Double

        public var front: PanelContent? { tabs.indices.contains(selected) ? tabs[selected] : nil }
    }

    /// The panels in reading order of the layout.
    public var panels: [Panel] { panels(x: 0, y: 0, width: 1, height: 1) }

    private func panels(x: Double, y: Double, width: Double, height: Double) -> [Panel] {
        switch self {
        case .tabs(let tabs, let selected):
            return [Panel(tabs: tabs, selected: selected, x: x, y: y, width: width, height: height)]
        case .split(let axis, let children):
            let isRow = axis == .horizontal
            var start = isRow ? x : y
            let sizes = Self.sizes(of: children, in: isRow ? width : height, gap: 0)
            return zip(children, sizes).flatMap { child, size in
                defer { start += size }
                return isRow
                    ? child.node.panels(x: start, y: y, width: size, height: height)
                    : child.node.panels(x: x, y: start, width: width, height: size)
            }
        }
    }

    public func panel(with content: PanelContent) -> Panel? {
        panels.first { $0.tabs.contains(content) }
    }

    // MARK: Moving

    /// Puts something that is in the layout in another place.
    public func moving(_ content: PanelContent, to target: Target) -> PanelNode {
        guard let from = panel(with: content), let index = from.tabs.firstIndex(of: content)
        else { return self }
        switch target {
        case .tabs(let anchor, var place):
            guard let to = panel(with: anchor) else { return self }
            if to.tabs == from.tabs {
                // Taking it out moves the tabs after it.
                if place > index { place -= 1 }
                var tabs = from.tabs
                tabs.remove(at: index)
                place = min(max(0, place), tabs.count)
                tabs.insert(content, at: place)
                return replacing(from.tabs, with: .tabs(tabs, selected: place)).tidy
            }
            let new = to.tabs.inserted(content, at: place)
            return removing(content)
                .replacing(to.tabs, with: .tabs(new.tabs, selected: new.index)).tidy
        case .side(let side, let anchor):
            guard let to = panel(with: anchor) else { return self }
            let left = to.tabs.filter { $0 != content }
            // A panel cannot go beside itself.
            guard !left.isEmpty else { return self }
            let rest = removing(content)
            guard let stays = rest.panel(with: left[0]) else { return self }
            let old = PanelNode.tabs(stays.tabs, selected: stays.selected)
            let pair = [old, .tabs([content], selected: 0)].map { Child($0) }
            let split = PanelNode.split(side.axis, side.isFirst ? pair.reversed() : pair)
            return rest.replacing(stays.tabs, with: split).tidy
        }
    }

    /// Moves something one step, for the keyboard: into the panel on that side, or else into a
    /// new one at the edge. Nil when it is already as far as it can go.
    public func moving(_ content: PanelContent, toward side: Side) -> PanelNode? {
        guard let from = panel(with: content) else { return nil }
        if let next = neighbor(of: content, on: side), let anchor = next.tabs.first {
            return moving(content, to: .tabs(of: anchor, at: next.tabs.count))
        }
        if from.tabs.count > 1, let other = from.tabs.first(where: { $0 != content }) {
            return moving(content, to: .side(side, of: other))
        }
        guard panels.count > 1 else { return nil }
        let pair = [Child(removing(content), weight: 2), Child(.tabs([content], selected: 0))]
        let moved = PanelNode.split(side.axis, side.isFirst ? pair.reversed() : pair).tidy
        return moved.hasSamePlaces(as: self) ? nil : moved
    }

    /// The panel next to this one, the one that shares the longest edge with it.
    public func neighbor(of content: PanelContent, on side: Side) -> Panel? {
        guard let from = panel(with: content) else { return nil }
        let nearly = 1e-6
        func shared(_ other: Panel) -> Double {
            let touches =
                switch side {
                case .left: abs(other.x + other.width - from.x) < nearly
                case .right: abs(from.x + from.width - other.x) < nearly
                case .up: abs(other.y + other.height - from.y) < nearly
                case .down: abs(from.y + from.height - other.y) < nearly
                }
            guard touches, other.tabs != from.tabs else { return 0 }
            return side.axis == .horizontal
                ? min(from.y + from.height, other.y + other.height) - max(from.y, other.y)
                : min(from.x + from.width, other.x + other.width) - max(from.x, other.x)
        }
        let nearby = panels.map { ($0, shared($0)) }.filter { $0.1 > nearly }
        return nearby.max { $0.1 < $1.1 }?.0
    }

    /// Sizes do not count.
    func hasSamePlaces(as other: PanelNode) -> Bool {
        func shape(_ node: PanelNode) -> PanelNode {
            guard case .split(let axis, let children) = node else { return node }
            return .split(axis, children.map { Child(shape($0.node)) })
        }
        return shape(self) == shape(other)
    }

    /// Where something lands that is dropped here, and the part of the whole that shows it.
    /// The middle of a panel is among its tabs, and its edges are beside it.
    public func drop(x: Double, y: Double) -> (target: Target, area: Panel)? {
        let hit = panels.first {
            $0.x <= x && x < $0.x + $0.width && $0.y <= y && y < $0.y + $0.height
        }
        guard let hit, let anchor = hit.front, hit.width > 0, hit.height > 0 else { return nil }
        let (h, v) = ((x - hit.x) / hit.width, (y - hit.y) / hit.height)
        let edges: [(Side, Double)] = [(.left, h), (.right, 1 - h), (.up, v), (.down, 1 - v)]
        guard let (side, distance) = edges.min(by: { $0.1 < $1.1 }), distance < 0.25 else {
            return (.tabs(of: anchor, at: hit.tabs.count), hit)
        }
        let isRow = side.axis == .horizontal
        let (width, height) = (hit.width / (isRow ? 2 : 1), hit.height / (isRow ? 1 : 2))
        let half = Panel(
            tabs: hit.tabs, selected: hit.selected,
            x: side == .right ? hit.x + width : hit.x, y: side == .down ? hit.y + height : hit.y,
            width: width, height: height)
        return (.side(side, of: anchor), half)
    }

    // MARK: Resizing

    /// No panel gets smaller than this share of its split.
    public static let smallestShare = 0.12

    /// Moves the line after a child of the split at `path`, by a share of that split.
    /// The path holds the number of the child to go into, from the outside in.
    public func resizing(at path: [Int], after index: Int, by share: Double) -> PanelNode {
        guard case .split(let axis, var children) = self, share.isFinite else { return self }
        if let first = path.first {
            guard children.indices.contains(first) else { return self }
            children[first].node = children[first].node
                .resizing(at: Array(path.dropFirst()), after: index, by: share)
            return .split(axis, children)
        }
        guard index >= 0, index + 1 < children.count else { return self }
        var sizes = Self.sizes(of: children, in: 1, gap: 0)
        let both = sizes[index] + sizes[index + 1]
        let smallest = min(Self.smallestShare, both / 2)
        sizes[index] = min(max(smallest, sizes[index] + share), both - smallest)
        sizes[index + 1] = both - sizes[index]
        for place in children.indices { children[place].weight = sizes[place] }
        return .split(axis, children)
    }

    /// Makes the panel with this in it larger or smaller, for the keyboard.
    public func growing(_ content: PanelContent, along axis: Axis, by share: Double) -> PanelNode {
        guard case .split(let own, var children) = self,
            let index = children.firstIndex(where: { $0.node.contents.contains(content) })
        else { return self }
        let inner = children[index].node.growing(content, along: axis, by: share)
        if inner != children[index].node {
            children[index].node = inner
            return .split(own, children)
        }
        guard own == axis, children.count > 1 else { return self }
        // The last one has its line before it.
        return index + 1 < children.count
            ? resizing(at: [], after: index, by: share)
            : resizing(at: [], after: index - 1, by: -share)
    }

    // MARK: Saved layouts

    /// What a saved layout is worth: itself, or the standard one when it is damaged.
    public static func restored(from data: Data) -> PanelNode {
        guard let node = try? JSONDecoder().decode(PanelNode.self, from: data) else {
            return .standard
        }
        let contents = node.contents
        // Without the chat, there would be no way to work in it.
        guard contents.contains(.chat), Set(contents).count == contents.count else {
            return .standard
        }
        return node.tidy
    }

    /// The same layout in its simplest form: no empty panels, no split with a single child, and
    /// no split directly in another one of the same direction.
    var tidy: PanelNode { tidied ?? .standard }

    private var tidied: PanelNode? {
        switch self {
        case .tabs(let tabs, let selected):
            return tabs.isEmpty
                ? nil : .tabs(tabs, selected: min(max(0, selected), tabs.count - 1))
        case .split(let axis, let children):
            let shares = Self.sizes(of: children, in: 1, gap: 0)
            var flat: [Child] = []
            for (child, share) in zip(children, shares) {
                guard let node = child.node.tidied else { continue }
                if case .split(axis, let inner) = node {
                    let parts = Self.sizes(of: inner, in: share, gap: 0)
                    flat += zip(inner, parts).map { Child($0.node, weight: $1) }
                } else {
                    flat.append(Child(node, weight: share))
                }
            }
            return flat.count > 1 ? .split(axis, flat) : flat.first?.node
        }
    }

    // MARK: Parts

    private func removing(_ content: PanelContent) -> PanelNode { keeping { $0 != content } }

    /// Finds a panel by its tabs.
    private func replacing(_ tabs: [PanelContent], with node: PanelNode) -> PanelNode {
        switch self {
        case .tabs(let own, _): own == tabs ? node : self
        case .split(let axis, let children):
            .split(
                axis,
                children.map { Child($0.node.replacing(tabs, with: node), weight: $0.weight) })
        }
    }
}

extension [PanelContent] {
    fileprivate func inserted(
        _ content: PanelContent, at place: Int
    ) -> (tabs: [PanelContent], index: Int) {
        let index = Swift.min(Swift.max(0, place), count)
        var tabs = self
        tabs.insert(content, at: index)
        return (tabs, index)
    }
}
