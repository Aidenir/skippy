import AppKit
import SkipperCore
import SwiftUI

/// A text field that grows. Return sends, and Shift-Return or Option-Return starts a new
/// line. The user can choose that Return starts one too. ⌘Return always sends.
///
/// AppKit's text view leaves Return to the input method while it composes a character, which
/// a key handler in SwiftUI would take away.
struct MessageField: NSViewRepresentable {
    @Binding var text: String
    @Binding var height: CGFloat
    @Binding var completion: Completion?
    let returnStartsLine: Bool
    let handle: MessageFieldHandle
    let onSend: () -> Void
    /// Returns whether the list of matches took the key.
    let onKey: (MessageFieldKey) -> Bool
    /// Returns whether it took what was pasted or dropped.
    let onPaste: (NSPasteboard) -> Bool

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        let view = MessageTextView(frame: .zero)
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.autoresizingMask = [.width]
        view.maxSize = NSSize(
            width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        view.textContainer?.widthTracksTextView = true
        scroll.documentView = view
        view.onPaste = { [coordinator = context.coordinator] in coordinator.field.onPaste($0) }
        view.onSend = { [coordinator = context.coordinator] in coordinator.field.onSend() }
        handle.view = view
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
        view.setSelectedRange(NSRange(location: view.string.utf16.count, length: 0))
        context.coordinator.measure(view)
        context.coordinator.look(at: view)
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
            look(at: view)
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            if let view = notification.object as? NSTextView { look(at: view) }
        }

        /// Finds the word that a list could complete.
        func look(at view: NSTextView) {
            let selection = view.selectedRange()
            let text = view.string
            var found: Completion?
            if selection.length == 0, !view.hasMarkedText(),
                let cursor = Range(selection, in: text)?.lowerBound
            {
                found = Completion(in: text, at: cursor)
            }
            Task { if field.completion != found { field.completion = found } }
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
            if let key = MessageFieldKey(selector), field.onKey(key) { return true }
            guard selector == #selector(NSResponder.insertNewline) else { return false }
            let isShifted = NSApp.currentEvent?.modifierFlags.contains(.shift) == true
            if field.returnStartsLine || isShifted {
                view.insertNewlineIgnoringFieldEditor(nil)
            } else {
                field.onSend()
            }
            return true
        }
    }
}

/// A key that a list of matches can use.
enum MessageFieldKey {
    case up, down, choose, close

    init?(_ selector: Selector) {
        switch selector {
        case #selector(NSResponder.moveUp): self = .up
        case #selector(NSResponder.moveDown): self = .down
        case #selector(NSResponder.insertNewline), #selector(NSResponder.insertTab):
            self = .choose
        case #selector(NSResponder.cancelOperation): self = .close
        default: return nil
        }
    }
}

/// Changes the text the way typing does, so that undo works and the cursor ends up behind it.
@MainActor final class MessageFieldHandle {
    fileprivate(set) weak var view: NSTextView?

    func replace(_ range: Range<String.Index>, with text: String) {
        guard let view, range.upperBound <= view.string.endIndex else { return }
        view.insertText(text, replacementRange: NSRange(range, in: view.string))
    }

    func focus() {
        if let view { view.window?.makeFirstResponder(view) }
    }
}

/// Offers files and long text to the message box first, and takes the rest as plain text.
final class MessageTextView: NSTextView {
    var onPaste: ((NSPasteboard) -> Bool)?
    var onSend: (() -> Void)?

    /// ⌘Return, also on the number pad. Every view in the window is asked, not only this one
    /// while the user types in it.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
        guard modifiers == .command, event.keyCode == 36 || event.keyCode == 76,
            window?.firstResponder === self, !hasMarkedText()
        else { return super.performKeyEquivalent(with: event) }
        onSend?()
        return true
    }

    override func paste(_ sender: Any?) {
        if onPaste?(.general) != true { pasteAsPlainText(sender) }
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        onPaste?(sender.draggingPasteboard) == true || super.performDragOperation(sender)
    }
}
