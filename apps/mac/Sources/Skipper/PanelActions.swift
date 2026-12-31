import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

struct ClosedPanel {
    let content: PanelContent
    let layout: PanelNode
}

/// What the keyboard does with panels.
extension AppModel {
    /// The front tab of the panel that the keyboard works in.
    private func focusedTab(in layout: PanelNode, of chat: Chat) -> PanelContent {
        focusedPanels[chat.id].flatMap { layout.panel(with: $0)?.front } ?? .chat
    }

    func canArrange(_ action: AppAction) -> Bool {
        guard let chat else { return false }
        let layout = layout(of: chat)
        let tab = focusedTab(in: layout, of: chat)
        switch action {
        case .closePanel: return tab != .chat
        case .reopenPanel: return closedPanels[chat.id]?.isEmpty == false
        case .nextTab: return (layout.panel(with: tab)?.tabs.count ?? 0) > 1
        case .nextPanel, .resetPanels: return layout.panels.count > 1
        default: return arranged(layout, tab, action) != nil
        }
    }

    func arrange(_ action: AppAction) {
        guard let chat else { return }
        let layout = layout(of: chat)
        let tab = focusedTab(in: layout, of: chat)
        switch action {
        case .closePanel:
            if case .terminal(let id) = tab { confirmClose(id) } else { close(tab, in: chat) }
        case .reopenPanel: reopen(in: chat)
        case .nextTab:
            guard let panel = layout.panel(with: tab) else { return }
            let next = panel.tabs[(panel.selected + 1) % panel.tabs.count]
            show(next, in: chat)
            ProbeView.focus(next)
        case .nextPanel:
            let panels = layout.panels
            guard let index = panels.firstIndex(where: { $0.front == tab }),
                let next = panels[(index + 1) % panels.count].front
            else { return }
            focusedPanels[chat.id] = next
            ProbeView.focus(next)
        case .resetPanels: reset(layout, of: chat)
        default:
            guard let new = arranged(layout, tab, action) else { return }
            preferences.setLayout(new, for: chat.id)
            focusedPanels[chat.id] = tab
            ProbeView.focus(tab)
        }
    }

    /// Nil when that changes nothing.
    private func arranged(
        _ layout: PanelNode, _ tab: PanelContent, _ action: AppAction
    ) -> PanelNode? {
        let step = 0.05
        let new: PanelNode?
        switch action {
        case .movePanelLeft: new = layout.moving(tab, toward: .left)
        case .movePanelRight: new = layout.moving(tab, toward: .right)
        case .movePanelUp: new = layout.moving(tab, toward: .up)
        case .movePanelDown: new = layout.moving(tab, toward: .down)
        case .widenPanel: new = layout.growing(tab, along: .horizontal, by: step)
        case .narrowPanel: new = layout.growing(tab, along: .horizontal, by: -step)
        case .raisePanel: new = layout.growing(tab, along: .vertical, by: step)
        case .lowerPanel: new = layout.growing(tab, along: .vertical, by: -step)
        default: new = nil
        }
        return new == layout ? nil : new
    }

    /// Puts it back where it was, or in its usual place when the layout has changed since.
    private func reopen(in chat: Chat) {
        guard let closed = closedPanels[chat.id]?.popLast() else { return }
        let without = closed.layout.keeping { $0 != closed.content }
        if without == layout(of: chat) {
            preferences.setLayout(closed.layout, for: chat.id)
        }
        show(closed.content, in: chat)
        ProbeView.focus(closed.content)
    }

    /// The standard places, with everything that is open.
    private func reset(_ layout: PanelNode, of chat: Chat) {
        var new = PanelNode.standard
        for content in layout.contents {
            switch content {
            case .chat: break
            case .terminal(let id): new = new.adding(terminal: id)
            case .files, .file, .changes: new = new.adding(file: content)
            }
        }
        preferences.setLayout(new, for: chat.id)
    }
}

/// Lies behind a panel, and notices when something in the panel gets the keyboard.
struct PanelProbe: NSViewRepresentable {
    let content: PanelContent?
    let gotFocus: @MainActor () -> Void

    func makeNSView(context: Context) -> ProbeView { ProbeView() }

    func updateNSView(_ view: ProbeView, context: Context) {
        view.content = content
        view.gotFocus = gotFocus
    }
}

final class ProbeView: NSView {
    fileprivate var content: PanelContent?
    fileprivate var gotFocus: (@MainActor () -> Void)?
    private var watching: NSKeyValueObservation?

    private static let all = NSHashTable<ProbeView>.weakObjects()

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        Self.all.add(self)
        watching = window?.observe(\.firstResponder) { [weak self] _, _ in
            // After the change, and not while SwiftUI is still drawing.
            Task { @MainActor [weak self] in self?.check() }
        }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    private func check() {
        guard let view = window?.firstResponder as? NSView, holds(view) else { return }
        gotFocus?()
    }

    private func holds(_ view: NSView) -> Bool {
        let area = convert(bounds, to: nil)
        let other = view.convert(view.visibleRect, to: nil)
        return !other.isEmpty && area.contains(NSPoint(x: other.midX, y: other.midY))
    }

    /// Gives the keyboard to whatever takes text in the panel with this in front.
    static func focus(_ content: PanelContent) {
        Task {
            // The panel has to be drawn first.
            try? await Task.sleep(for: .milliseconds(50))
            guard let probe = all.allObjects.first(where: { $0.content == content && $0.window != nil }),
                let window = probe.window, let root = window.contentView
            else { return }
            var waiting = [root]
            while let view = waiting.popLast() {
                if view.acceptsFirstResponder, view is NSTextInputClient || view is NSTextField,
                    !view.isHiddenOrHasHiddenAncestor, probe.holds(view)
                {
                    window.makeFirstResponder(view)
                    return
                }
                waiting += view.subviews
            }
        }
    }
}
