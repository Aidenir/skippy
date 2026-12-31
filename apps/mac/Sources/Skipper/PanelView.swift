import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// Draws a chat's layout. The rules for changing it are in `PanelNode`.
struct PanelView: View {
    let layout: PanelNode
    let session: ServerSession
    let chat: Chat
    @State private var drag = PanelDrag()
    @Environment(AppModel.self) private var model

    var body: some View {
        GeometryReader { space in
            PanelTree(node: root, path: [], session: session, chat: chat, drag: drag)
                .overlay(alignment: .topLeading) {
                    if let area = drag.area {
                        Rectangle()
                            .fill(Theme.blue.opacity(0.18))
                            .strokeBorder(Theme.blue, lineWidth: 1.5)
                            .frame(
                                width: space.size.width * area.width,
                                height: space.size.height * area.height
                            )
                            .offset(x: space.size.width * area.x, y: space.size.height * area.y)
                            .allowsHitTesting(false)
                    }
                }
                .onAppear { drag.size = space.size }
                .onChange(of: space.size) { drag.size = space.size }
        }
        .coordinateSpace(.named(PanelDrag.space))
    }

    /// A chat alone also goes in a split, so that it stays as it is, such as how far it is
    /// scrolled, when something joins it.
    private var root: PanelNode {
        if case .tabs = layout { .split(.vertical, [.init(layout)]) } else { layout }
    }
}

/// A tab that is on its way to another place.
@MainActor @Observable
final class PanelDrag {
    nonisolated static let space = "panels"

    private(set) var area: PanelNode.Panel?
    @ObservationIgnored private var target: PanelNode.Target?
    @ObservationIgnored var size = CGSize.zero
    /// Where the tabs are, to drop something between two of them.
    @ObservationIgnored var tabs: [PanelContent: CGRect] = [:]

    func move(to point: CGPoint, in layout: PanelNode) {
        (target, area) = (nil, nil)
        guard size.width > 0, size.height > 0 else { return }
        let all = Set(layout.contents)
        if let hit = tabs.first(where: { all.contains($0.key) && $0.value.contains(point) }),
            let panel = layout.panel(with: hit.key), let index = panel.tabs.firstIndex(of: hit.key)
        {
            target = .tabs(of: hit.key, at: point.x < hit.value.midX ? index : index + 1)
            area = panel
        } else if let drop = layout.drop(x: point.x / size.width, y: point.y / size.height) {
            (target, area) = (drop.target, drop.area)
        }
    }

    /// Where it was dropped, if that is a place for it.
    func end() -> PanelNode.Target? {
        defer { (target, area) = (nil, nil) }
        return target
    }
}

private struct PanelTree: View {
    let node: PanelNode
    /// The way to this node, as numbers of children.
    let path: [Int]
    let session: ServerSession
    let chat: Chat
    let drag: PanelDrag

    /// Panels fill the window, with only a line between them.
    private static let gap = 1.0

    var body: some View {
        switch node {
        case .tabs(let contents, let selected):
            TabGroup(
                contents: contents, selected: selected, session: session, chat: chat, drag: drag)
        case .split(let axis, let children):
            GeometryReader { space in
                let isRow = axis == .horizontal
                let length = isRow ? space.size.width : space.size.height
                let sizes = PanelNode.sizes(of: children, in: length, gap: Self.gap)
                let layout =
                    isRow ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
                layout {
                    ForEach(children.indices, id: \.self) { index in
                        PanelTree(
                            node: children[index].node, path: path + [index], session: session,
                            chat: chat, drag: drag
                        )
                        .frame(
                            width: isRow ? sizes[index] : nil, height: isRow ? nil : sizes[index]
                        )
                        .clipped()
                        if index + 1 < children.count {
                            SplitLine(
                                axis: axis, path: path, index: index, length: sizes.reduce(0, +),
                                chat: chat
                            )
                            .frame(
                                width: isRow ? Self.gap : nil, height: isRow ? nil : Self.gap
                            )
                            // The part that can be dragged is wider than the line.
                            .zIndex(1)
                        }
                    }
                }
            }
        }
    }
}

/// The line between two panels, which can be dragged.
private struct SplitLine: View {
    let axis: PanelNode.Axis
    let path: [Int]
    let index: Int
    let length: Double
    let chat: Chat
    /// The layout when dragging began, so that going back also goes back in size.
    @State private var start: PanelNode?
    @State private var isHovered = false
    @Environment(AppModel.self) private var model

    var body: some View {
        Rectangle().fill(Theme.line).overlay { handle }
    }

    private var handle: some View {
        let isRow = axis == .horizontal
        return Rectangle()
            .fill(isHovered || start != nil ? Theme.muted : .clear)
            .frame(width: isRow ? 3 : nil, height: isRow ? nil : 3)
            .frame(width: isRow ? 9 : nil, height: isRow ? nil : 9)
            .contentShape(.rect)
            .onHover { isInside in
                isHovered = isInside
                if isInside {
                    (isRow ? NSCursor.resizeLeftRight : .resizeUpDown).set()
                } else {
                    NSCursor.arrow.set()
                }
            }
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { drag in
                        let from = start ?? model.layout(of: chat)
                        start = from
                        resize(from, by: isRow ? drag.translation.width : drag.translation.height)
                    }
                    .onEnded { _ in
                        start = nil
                        model.preferences.setLayout(model.layout(of: chat), for: chat.id)
                    }
            )
            .accessibilityElement()
            .accessibilityLabel(isRow ? "Line between left and right" : "Line between top and bottom")
            .accessibilityAdjustableAction { direction in
                let step = direction == .increment ? 0.05 : -0.05
                let layout = model.layout(of: chat).resizing(at: path, after: index, by: step)
                model.preferences.setLayout(layout, for: chat.id)
            }
    }

    private func resize(_ layout: PanelNode, by distance: Double) {
        guard length > 0 else { return }
        model.preferences.setLayout(
            layout.resizing(at: path, after: index, by: distance / length), for: chat.id,
            isSaved: false)
    }
}

private struct TabGroup: View {
    let contents: [PanelContent]
    let selected: Int
    let session: ServerSession
    let chat: Chat
    let drag: PanelDrag
    @Environment(AppModel.self) private var model

    private var front: PanelContent? {
        contents.indices.contains(selected) ? contents[selected] : nil
    }
    private var isAlone: Bool { model.layout(of: chat).panels.count < 2 }
    /// The keyboard works in this panel. Its front tab stands out from those of the others.
    private var isFocused: Bool {
        isAlone || contents.contains(model.focusedPanels[chat.id] ?? .chat)
    }

    var body: some View {
        VStack(spacing: 0) {
            // A chat that is all there is needs no tab.
            if contents != [.chat] || !isAlone { tabs }
            if contents.indices.contains(selected) {
                switch contents[selected] {
                case .chat: ChatView(session: session, chat: chat)
                case .terminal(let id):
                    if let terminal = session.overview.terminals[id] {
                        TerminalPanel(session: session, terminal: terminal).id(id)
                    }
                case .files:
                    if let files = model.files(of: chat) { FileListPanel(files: files, chat: chat) }
                case .file(let path):
                    if let document = model.files(of: chat)?.document(path) {
                        FilePanel(document: document, chat: chat, session: session).id(path)
                    }
                case .changes(let source):
                    if let changes = model.changes(source, in: chat) {
                        ChangesPanel(changes: changes, session: session, chat: chat).id(source)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Theme.panel)
        .clipped()
        .background {
            PanelProbe(content: front) {
                if let front { model.focusedPanels[chat.id] = front }
            }
        }
    }

    private var tabs: some View {
        HStack(spacing: 0) {
            ScrollView(.horizontal) {
                HStack(spacing: 0) {
                    ForEach(contents, id: \.self) { content in
                        PanelTab(
                            title: title(content),
                            isSelected: contents.firstIndex(of: content) == selected,
                            isFocused: isFocused,
                            isEdited: isEdited(content),
                            close: closing(content)
                        ) {
                            model.show(content, in: chat)
                        }
                        .onGeometryChange(for: CGRect.self) {
                            $0.frame(in: .named(PanelDrag.space))
                        } action: {
                            drag.tabs[content] = $0
                        }
                        .simultaneousGesture(moving(content))
                    }
                }
            }
            .scrollIndicators(.never)
            if contents.contains(where: \.isTerminal) {
                Button(AppAction.newTerminal.title(in: model), systemImage: "plus") {
                    AppAction.newTerminal.run(in: model)
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .foregroundStyle(Theme.muted)
                .frame(width: 38, height: 38)
                .help(AppAction.newTerminal.title(in: model))
                .disabled(!AppAction.newTerminal.isEnabled(in: model))
            }
        }
        .font(.system(size: 13))
        .frame(height: 38)
        .background(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
        .background(Theme.sidebar)
    }

    private func moving(_ content: PanelContent) -> some Gesture {
        DragGesture(minimumDistance: 8, coordinateSpace: .named(PanelDrag.space))
            .onChanged { drag.move(to: $0.location, in: model.layout(of: chat)) }
            .onEnded { _ in
                guard let target = drag.end() else { return }
                let layout = model.layout(of: chat).moving(content, to: target)
                model.preferences.setLayout(layout, for: chat.id)
                model.focusedPanels[chat.id] = content
            }
    }

    private func closing(_ content: PanelContent) -> (() -> Void)? {
        switch content {
        case .chat: return nil
        case .terminal(let id): return { model.confirmClose(id) }
        case .files, .file, .changes: return { model.close(content, in: chat) }
        }
    }

    private func isEdited(_ content: PanelContent) -> Bool {
        guard case .file(let path) = content else { return false }
        return model.files(of: chat)?.document(path).isEdited ?? false
    }

    private func title(_ content: PanelContent) -> String {
        switch content {
        case .chat: "Chat"
        case .terminal(let id): session.overview.terminals[id]?.name ?? "Terminal"
        case .files: "Files"
        case .file(let path): fileName(path)
        case .changes(.pullRequest(let id)):
            session.overview.pullRequests[id].map { "Changes in #\($0.number)" } ?? "Changes"
        case .changes(let source): "Changes in \(session.overview.name(of: source))"
        }
    }
}

private struct PanelTab: View {
    let title: String
    let isSelected: Bool
    /// The keyboard works in its panel.
    let isFocused: Bool
    /// It has changes that are not saved.
    let isEdited: Bool
    /// Nil for a chat, which stays.
    let close: (() -> Void)?
    let select: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Button(action: select) {
                Text(title.count > 32 ? "\(title.prefix(31))…" : title)
                    .fixedSize().frame(maxHeight: .infinity).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isSelected ? .isSelected : [])
            if isEdited {
                Circle().fill(Theme.text).frame(width: 7, height: 7)
                    .accessibilityElement().accessibilityLabel("Not saved").help("Not saved")
            }
            if let close {
                Button("Close \(title)", systemImage: "xmark", action: close)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .font(.system(size: 10))
                    .foregroundStyle(Theme.muted)
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 38)
        .foregroundStyle(isSelected && isFocused ? Theme.text : Theme.muted)
        .overlay(alignment: .bottom) {
            if isSelected {
                Rectangle().fill(isFocused ? Theme.text : Theme.strongLine)
                    .frame(height: isFocused ? 2 : 1)
            }
        }
    }
}
