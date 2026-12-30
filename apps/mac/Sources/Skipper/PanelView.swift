import SkipperCore
import SkipperProtocol
import SwiftUI

/// Draws a chat's layout. Moving panels comes later, and only has to change the tree.
struct PanelView: View {
    let node: PanelNode
    let session: ServerSession
    let chat: Chat

    /// For a whole layout. A chat alone also goes in a split, so that it stays as it is, such as
    /// how far it is scrolled, when a terminal joins it.
    init(layout: PanelNode, session: ServerSession, chat: Chat) {
        let node =
            if case .tabs = layout { PanelNode.split(.vertical, [.init(layout)]) } else { layout }
        self.init(node: node, session: session, chat: chat)
    }

    private init(node: PanelNode, session: ServerSession, chat: Chat) {
        self.node = node
        self.session = session
        self.chat = chat
    }

    var body: some View {
        switch node {
        case .tabs(let contents, let selected):
            TabGroup(contents: contents, selected: selected, session: session, chat: chat)
        case .split(let axis, let children):
            GeometryReader { space in
                let isHorizontal = axis == .horizontal
                let length = isHorizontal ? space.size.width : space.size.height
                let sizes = PanelNode.sizes(of: children, in: length, gap: 8)
                let layout =
                    isHorizontal
                    ? AnyLayout(HStackLayout(spacing: 8)) : AnyLayout(VStackLayout(spacing: 8))
                layout {
                    ForEach(children.indices, id: \.self) { index in
                        PanelView(node: children[index].node, session: session, chat: chat)
                            .frame(
                                width: isHorizontal ? sizes[index] : nil,
                                height: isHorizontal ? nil : sizes[index])
                    }
                }
            }
        }
    }
}

private struct TabGroup: View {
    let contents: [PanelContent]
    let selected: Int
    let session: ServerSession
    let chat: Chat
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 0) {
            // A chat alone needs no tab to choose it. The other tabs also close what they show.
            if contents != [.chat] { tabs }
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
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Theme.panel)
        .clipShape(.rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.line))
    }

    private var tabs: some View {
        HStack(spacing: 0) {
            ScrollView(.horizontal) {
                HStack(spacing: 0) {
                    ForEach(contents, id: \.self) { content in
                        PanelTab(
                            title: title(content),
                            isSelected: contents.firstIndex(of: content) == selected,
                            isEdited: isEdited(content),
                            close: closing(content)
                        ) {
                            model.show(content, in: chat)
                        }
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
        .background(Theme.sidebar)
    }

    private func closing(_ content: PanelContent) -> (() -> Void)? {
        switch content {
        case .chat: return nil
        case .terminal(let id): return { model.confirmClose(id) }
        case .files, .file: return { model.close(content, in: chat) }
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
        }
    }
}

private struct PanelTab: View {
    let title: String
    let isSelected: Bool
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
        .overlay(alignment: .bottom) {
            Rectangle().fill(isSelected ? Theme.text : .clear).frame(height: 1)
        }
    }
}
