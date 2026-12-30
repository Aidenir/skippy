import AppKit
import SkipperCore
import SwiftUI

/// The text of a file, to edit.
struct FileEditor: NSViewRepresentable {
    let document: FileDocument
    /// These two tell SwiftUI when there is something new to show.
    let generation: Int
    let line: Int?

    init(document: FileDocument) {
        self.document = document
        generation = document.generation
        line = document.goesToLine
    }

    func makeNSView(context: Context) -> NSView {
        let editor = CodeEditor.of(document)
        // A view of its own around it, because the old one can go after the new one has come.
        let holder = NSView()
        editor.frame = holder.bounds
        editor.autoresizingMask = [.width, .height]
        holder.addSubview(editor)
        return holder
    }

    func updateNSView(_ view: NSView, context: Context) {
        CodeEditor.of(document).follow(document)
    }
}

/// Text to compare with, which only shows.
struct CodeReader: NSViewRepresentable {
    let text: String
    let path: String

    func makeNSView(context: Context) -> CodeEditor { CodeEditor(path: path, isEditable: false) }

    func updateNSView(_ view: CodeEditor, context: Context) { view.show(text) }
}

/// An `NSTextView` with colors. A document keeps its own, with what can be undone and how
/// far it is scrolled, while another tab is in front.
final class CodeEditor: NSScrollView, NSTextViewDelegate {
    private let storage = NSTextStorage()
    private let textView: CodeTextView
    private let language: CodeLanguage?
    private let undo = UndoManager()
    private weak var document: FileDocument?
    private var generation = 0
    private var coloring: Task<Void, Never>?

    private static let font = NSFont.monospacedSystemFont(ofSize: 12.5, weight: .regular)
    /// Coloring a longer file again after each change would make typing slow.
    private static let longestColored = 300_000

    static func of(_ document: FileDocument) -> CodeEditor {
        if let editor = document.editor as? CodeEditor { return editor }
        let editor = CodeEditor(path: document.path, isEditable: true)
        editor.document = document
        document.editor = editor
        return editor
    }

    init(path: String, isEditable: Bool) {
        language = CodeLanguage(path: path)
        let layout = NSLayoutManager()
        layout.allowsNonContiguousLayout = true
        storage.addLayoutManager(layout)
        // Lines do not wrap, so this is as wide as the longest one.
        let huge = CGFloat.greatestFiniteMagnitude
        let container = NSTextContainer(size: NSSize(width: huge, height: huge))
        container.widthTracksTextView = false
        layout.addTextContainer(container)
        textView = CodeTextView(frame: .zero, textContainer: container)
        super.init(frame: .zero)

        textView.delegate = self
        textView.isEditable = isEditable
        textView.isRichText = false
        textView.allowsUndo = true
        textView.usesFindBar = true
        textView.isIncrementalSearchingEnabled = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isAutomaticLinkDetectionEnabled = false
        textView.isAutomaticDataDetectionEnabled = false
        textView.isContinuousSpellCheckingEnabled = false
        textView.isGrammarCheckingEnabled = false
        textView.smartInsertDeleteEnabled = false
        textView.font = Self.font
        textView.textColor = NSColor(Theme.text)
        textView.backgroundColor = NSColor(Theme.panel)
        textView.insertionPointColor = NSColor(Theme.text)
        textView.selectedTextAttributes = [
            .backgroundColor: NSColor.white.withAlphaComponent(0.2)
        ]
        let style = NSMutableParagraphStyle()
        style.lineHeightMultiple = 1.2
        style.tabStops = []
        style.defaultTabInterval = 4 * Self.font.maximumAdvancement.width
        textView.defaultParagraphStyle = style
        textView.typingAttributes = [
            .font: Self.font, .foregroundColor: NSColor(Theme.text), .paragraphStyle: style,
        ]
        textView.textContainerInset = NSSize(width: 10, height: 12)
        textView.minSize = .zero
        textView.maxSize = NSSize(width: huge, height: huge)
        textView.isHorizontallyResizable = true
        textView.isVerticallyResizable = true
        textView.autoresizingMask = [.width, .height]
        textView.setAccessibilityLabel(fileName(path))

        documentView = textView
        hasVerticalScroller = true
        hasHorizontalScroller = true
        autohidesScrollers = true
        backgroundColor = NSColor(Theme.panel)
    }

    required init?(coder: NSCoder) { return nil }

    /// Shows what the document got from the server, and goes to the line it asks for.
    func follow(_ document: FileDocument) {
        if generation != document.generation {
            generation = document.generation
            show(document.text)
        }
        if let line = document.goesToLine, document.state == .text {
            go(to: line)
            // Not while SwiftUI is still drawing.
            Task { document.goesToLine = nil }
        }
    }

    func show(_ text: String) {
        // `==` would take text that only looks the same for the same.
        if (textView.string as NSString).isEqual(to: text), !text.isEmpty { return }
        let place = contentView.bounds.origin
        let selection = textView.selectedRange()
        undo.removeAllActions()
        storage.setAttributedString(
            NSAttributedString(string: text, attributes: textView.typingAttributes))
        textView.setSelectedRange(NSRange(location: min(selection.location, storage.length), length: 0))
        textView.indentation = text.indentation
        textView.newline = text.contains("\r\n") ? "\r\n" : "\n"
        color()
        contentView.scroll(to: place)
        reflectScrolledClipView(contentView)
    }

    private func go(to line: Int) {
        let text = storage.string as NSString
        var start = 0
        for _ in 1..<max(1, min(line, 1_000_000)) where start < text.length {
            start = NSMaxRange(text.lineRange(for: NSRange(location: start, length: 0)))
        }
        let range = text.lineRange(for: NSRange(location: min(start, text.length), length: 0))
        textView.setSelectedRange(NSRange(location: range.location, length: 0))
        // The view has no size yet when it was just made.
        Task {
            textView.scrollRangeToVisible(range)
            textView.showFindIndicator(for: range)
        }
    }

    // MARK: Changes

    func textDidChange(_ notification: Notification) {
        var text = textView.string
        // The text view goes on changing its own.
        text.makeContiguousUTF8()
        document?.text = text
        coloring?.cancel()
        coloring = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(60))
            if !Task.isCancelled { self?.color() }
        }
    }

    func undoManager(for view: NSTextView) -> UndoManager? { undo }

    private func color() {
        guard let language, let layout = textView.layoutManager else { return }
        let all = NSRange(location: 0, length: storage.length)
        layout.removeTemporaryAttribute(.foregroundColor, forCharacterRange: all)
        guard storage.length <= Self.longestColored else { return }
        for token in language.tokens(in: storage.string) {
            layout.addTemporaryAttribute(
                .foregroundColor, value: Self.color(of: token.kind),
                forCharacterRange: NSRange(token.range))
        }
    }

    private static func color(of kind: CodeToken.Kind) -> NSColor {
        switch kind {
        case .comment: NSColor(Theme.muted)
        case .string: NSColor(Theme.green)
        case .number: NSColor(Theme.orange)
        case .keyword: NSColor(Theme.purple)
        }
    }
}

private final class CodeTextView: NSTextView {
    var indentation = "\t"
    var newline = "\n"

    /// A new line starts as far in as the one before it.
    override func insertNewline(_ sender: Any?) {
        let text = string as NSString
        let place = selectedRange().location
        let start = text.lineRange(for: NSRange(location: place, length: 0)).location
        let before = text.substring(with: NSRange(location: start, length: place - start))
        insertText(newline + before.prefix { $0 == " " || $0 == "\t" }, replacementRange: selectedRange())
    }

    override func insertTab(_ sender: Any?) {
        insertText(indentation, replacementRange: selectedRange())
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard window?.firstResponder === self else { return super.performKeyEquivalent(with: event) }
        let keys = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            .subtracting(.capsLock)
        switch (event.charactersIgnoringModifiers?.lowercased(), keys) {
        case ("f", .command): find(.showFindInterface)
        case ("g", .command): find(.nextMatch)
        case ("g", [.command, .shift]): find(.previousMatch)
        case ("z", .command): undoManager?.undo()
        case ("z", [.command, .shift]): undoManager?.redo()
        default: return super.performKeyEquivalent(with: event)
        }
        return true
    }

    private func find(_ action: NSTextFinder.Action) {
        // The text view reads what to do from the tag of what was clicked.
        let sender = NSMenuItem()
        sender.tag = action.rawValue
        performTextFinderAction(sender)
    }
}
