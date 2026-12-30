import SkipperCore
import SkipperProtocol
import SwiftUI

/// Draws a chat's layout. Moving panels comes later, and only has to change the tree.
struct PanelView: View {
    let node: PanelNode
    let session: ServerSession
    let chat: Chat

    var body: some View {
        switch node {
        case .tabs(let contents, let selected):
            TabGroup(contents: contents, first: selected, session: session, chat: chat)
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
    let session: ServerSession
    let chat: Chat
    @State private var selected: Int

    init(contents: [PanelContent], first: Int, session: ServerSession, chat: Chat) {
        self.contents = contents
        self.session = session
        self.chat = chat
        _selected = State(initialValue: contents.indices.contains(first) ? first : 0)
    }

    var body: some View {
        VStack(spacing: 0) {
            // One panel needs no tab to choose it.
            if contents.count > 1 { tabs }
            if contents.indices.contains(selected) {
                switch contents[selected] {
                case .chat: ChatView(session: session, chat: chat)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.panel)
        .clipShape(.rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.line))
    }

    private var tabs: some View {
        HStack(spacing: 0) {
            ForEach(contents.indices, id: \.self) { index in
                Button(title(contents[index])) { selected = index }
                    .buttonStyle(.plain)
                    .padding(.horizontal, 14)
                    .frame(height: 38)
                    .overlay(alignment: .bottom) {
                        Rectangle().fill(index == selected ? Theme.text : .clear).frame(height: 1)
                    }
            }
            Spacer()
        }
        .font(.system(size: 13))
        .background(Theme.sidebar)
    }

    private func title(_ content: PanelContent) -> String {
        switch content {
        case .chat: "Chat"
        }
    }
}
