import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

struct ComposerView: View {
    let session: ServerSession
    let chat: Chat
    @Environment(AppModel.self) private var model
    @State private var height: CGFloat = 20

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            MessageField(text: draft, height: $height, onSend: send)
                .frame(height: min(max(height, 20), 200))
                .overlay(alignment: .topLeading) {
                    if draft.wrappedValue.isEmpty {
                        Text("Ask about the project, or give it new work")
                            .font(.system(size: 14))
                            .foregroundStyle(Theme.muted)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                }
            HStack(spacing: 10) {
                Circle().fill(Theme.agent(chat.agentId)).frame(width: 7, height: 7)
                Text(agentName).font(.system(size: 13)).foregroundStyle(Theme.muted)
                if let context = chat.context, context.sizeTokens > 0 {
                    let share = Double(context.usedTokens) / Double(context.sizeTokens)
                    Text("Memory \(Int((share * 100).rounded()))% full")
                        .font(.system(size: 12)).foregroundStyle(Theme.muted)
                        .help("How much of what the agent can keep in mind is used")
                }
                Spacer()
                if model.canStop {
                    round("stop.fill", "Stop the agent", isPrimary: false) {
                        AppAction.stopAgent.run(in: model)
                    }
                }
                round("arrow.up", "Send", isPrimary: true, action: send)
                    .disabled(!canSend)
                    .opacity(canSend ? 1 : 0.4)
            }
        }
        .padding(.init(top: 14, leading: 14, bottom: 10, trailing: 12))
        .background(Theme.card, in: .rect(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.strongLine))
    }

    private var agentName: String {
        session.agents.first { $0.id == chat.agentId }?.name ?? chat.agentId
    }

    private var draft: Binding<String> {
        Binding {
            model.drafts[chat.id] ?? ""
        } set: {
            model.drafts[chat.id] = $0
        }
    }

    private var message: String {
        draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var canSend: Bool {
        if case .stopped = session.status { return false }
        return !message.isEmpty
    }

    private func send() {
        guard canSend else { return }
        session.sendMessage(message, to: chat.id)
        model.drafts[chat.id] = nil
    }

    private func round(
        _ symbol: String, _ label: String, isPrimary: Bool, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(isPrimary ? Theme.panel : Theme.text)
                .frame(width: 30, height: 30)
                .background(isPrimary ? Theme.text : Theme.bubble, in: .rect(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .help(label)
    }
}

/// A text field that grows. Return sends, and Shift-Return or Option-Return starts a new line.
///
/// AppKit's text view leaves Return to the input method while it composes a character, which
/// a key handler in SwiftUI would take away.
private struct MessageField: NSViewRepresentable {
    @Binding var text: String
    @Binding var height: CGFloat
    let onSend: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        guard let view = scroll.documentView as? NSTextView else { return scroll }
        view.delegate = context.coordinator
        view.drawsBackground = false
        view.isRichText = false
        view.allowsUndo = true
        view.font = .systemFont(ofSize: 14)
        view.textColor = NSColor(Theme.text)
        view.insertionPointColor = NSColor(Theme.text)
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        // Agents get what was typed, so quotes and dashes stay plain.
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.setAccessibilityLabel("Message")
        view.postsFrameChangedNotifications = true
        context.coordinator.watch(view)
        Task { view.window?.makeFirstResponder(view) }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.field = self
        guard let view = scroll.documentView as? NSTextView, view.string != text else { return }
        view.string = text
        context.coordinator.measure(view)
    }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        var field: MessageField

        init(_ field: MessageField) {
            self.field = field
        }

        func watch(_ view: NSTextView) {
            NotificationCenter.default.addObserver(
                self, selector: #selector(frameChanged), name: NSView.frameDidChangeNotification,
                object: view)
        }

        @objc private func frameChanged(_ notification: Notification) {
            if let view = notification.object as? NSTextView { measure(view) }
        }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            field.text = view.string
            measure(view)
        }

        func measure(_ view: NSTextView) {
            guard let container = view.textContainer, let layout = view.layoutManager
            else { return }
            layout.ensureLayout(for: container)
            let height = ceil(layout.usedRect(for: container).height)
            // This can run while SwiftUI is updating, when state must not change.
            Task { if field.height != height { field.height = height } }
        }

        func textView(_ view: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard selector == #selector(NSResponder.insertNewline) else { return false }
            if NSApp.currentEvent?.modifierFlags.contains(.shift) == true {
                view.insertNewlineIgnoringFieldEditor(nil)
            } else {
                field.onSend()
            }
            return true
        }
    }
}
