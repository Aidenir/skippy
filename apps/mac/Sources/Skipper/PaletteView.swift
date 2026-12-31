import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// Finds and runs everything from the keyboard, on top of the window.
struct PaletteView: View {
    @Bindable var palette: Palette
    @Environment(AppModel.self) private var model
    @FocusState private var isTyping: Bool
    /// What the second Enter does.
    @State private var confirmation: Confirmation?

    var body: some View {
        ZStack(alignment: .top) {
            Color.black.opacity(0.35)
                .contentShape(.rect)
                .onTapGesture { model.closePalette() }
                .accessibilityHidden(true)
            VStack(spacing: 0) {
                field
                Rectangle().fill(Theme.line).frame(height: 1)
                if let confirmation {
                    question(confirmation)
                } else {
                    results
                }
            }
            .frame(maxWidth: 640)
            .background(Theme.sidebar, in: .rect(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Theme.strongLine))
            .shadow(color: .black.opacity(0.5), radius: 30, y: 12)
            .padding(.horizontal, 24)
            .padding(.top, 72)
        }
        .onAppear { isTyping = true }
        .onChange(of: palette.text) { confirmation = nil }
        .onExitCommand(perform: goBack)
        .accessibilityAddTraits(.isModal)
    }

    private var field: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass").foregroundStyle(Theme.muted)
            TextField("Search or run a command", text: $palette.text)
                .textFieldStyle(.plain)
                .font(.system(size: 17))
                .focused($isTyping)
                .onSubmit {
                    // SwiftUI takes the keyboard away after Enter.
                    isTyping = true
                    // Holding Enter down is not a second yes.
                    guard NSApp.currentEvent?.isRepeat != true else { return }
                    runSelected()
                }
                .onKeyPress(.downArrow) { move(by: 1) }
                .onKeyPress(.upArrow) { move(by: -1) }
            if palette.isSearching { ProgressView().controlSize(.small) }
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
    }

    private var results: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(palette.hits) { row($0) }
                    if !palette.messages.isEmpty {
                        Text("Messages")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(Theme.muted)
                            .padding(.horizontal, 10).padding(.top, 10).padding(.bottom, 4)
                            .accessibilityAddTraits(.isHeader)
                        ForEach(palette.messages) { row($0) }
                    }
                    if let failure = palette.failure {
                        Text("Messages could not be searched. \(failure)")
                            .font(.system(size: 13)).foregroundStyle(Theme.red).padding(10)
                    }
                    ForEach(palette.uses) { row($0) }
                    if palette.all.isEmpty, palette.failure == nil, !palette.isSearching {
                        Text("Nothing found.")
                            .font(.system(size: 13)).foregroundStyle(Theme.muted)
                            .frame(maxWidth: .infinity).padding(24)
                    }
                }
                .padding(6)
            }
            .frame(maxHeight: 420)
            .fixedSize(horizontal: false, vertical: true)
            .onChange(of: palette.selection) {
                if let selection = palette.selection { scroll.scrollTo(selection) }
            }
        }
    }

    private func row(_ hit: PaletteHit) -> some View {
        PaletteRow(hit: hit, isSelected: hit.id == palette.selection) {
            palette.selection = hit.id
            runSelected()
        }
        .id(hit.id)
    }

    private func question(_ confirmation: Confirmation) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(confirmation.title).font(.system(size: 15, weight: .semibold))
            Text(confirmation.message).font(.system(size: 13)).foregroundStyle(Theme.muted)
            HStack(spacing: 10) {
                Button("\(confirmation.button) ⏎") { run(confirmation) }
                    .buttonStyle(PrimaryButton())
                Button("Back ⎋", action: goBack).buttonStyle(SecondaryButton())
            }
            .padding(.top, 4)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func move(by steps: Int) -> KeyPress.Result {
        if confirmation == nil { palette.move(by: steps) }
        return .handled
    }

    private func goBack() {
        if confirmation == nil { model.closePalette() } else { confirmation = nil }
    }

    private func runSelected() {
        if let confirmation { return run(confirmation) }
        guard let hit = palette.selected else { return }
        model.run(hit.entry.target)
        if let asked = model.confirmation {
            // The palette asks by itself, so that a second Enter is enough.
            model.confirmation = nil
            confirmation = asked
        } else {
            model.closePalette()
        }
    }

    private func run(_ confirmation: Confirmation) {
        model.closePalette()
        confirmation.run()
    }
}

extension NSEvent {
    /// `isARepeat` raises an exception for anything but keys.
    fileprivate var isRepeat: Bool { type == .keyDown && isARepeat }
}

private struct PaletteRow: View {
    let hit: PaletteHit
    let isSelected: Bool
    let run: () -> Void

    var body: some View {
        RowButton(isSelected: isSelected, action: run) {
            Image(systemName: symbol).foregroundStyle(Theme.muted).frame(width: 18)
            if let excerpt = hit.excerpt {
                VStack(alignment: .leading, spacing: 2) {
                    text(excerpt).lineLimit(2)
                    Text(hit.entry.title).font(.system(size: 12)).foregroundStyle(Theme.muted)
                        .lineLimit(1)
                }
                .padding(.vertical, 6)
            } else {
                text(hit.title).lineLimit(1)
                Text(hit.entry.detail).foregroundStyle(Theme.muted).lineLimit(1)
            }
            Spacer(minLength: 8)
            if hit.entry.isArchived {
                Text("Archived").font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
            if let shortcut = action?.shortcut {
                Text(shortcut.symbols).foregroundStyle(Theme.muted)
            }
        }
        .font(.system(size: 14))
    }

    private var action: AppAction? {
        if case .action(let name) = hit.entry.target { AppAction(rawValue: name) } else { nil }
    }

    /// What was searched for is bold, and the rest a little darker.
    private func text(_ pieces: [SearchText]) -> Text {
        let isMarked = pieces.contains(where: \.matches)
        var all = AttributedString()
        for piece in pieces {
            var part = AttributedString(piece.text)
            part.foregroundColor = piece.matches || !isMarked ? Theme.text : Theme.muted
            if piece.matches { part.inlinePresentationIntent = .stronglyEmphasized }
            all += part
        }
        return Text(all)
    }

    private var symbol: String {
        switch hit.entry.target {
        case .action: "command"
        case .setting: "gearshape"
        case .server: "server.rack"
        case .project: "folder"
        case .task: "checklist"
        case .chat: "bubble.left"
        case .pullRequest: "arrow.triangle.pull"
        case .merge: "arrow.triangle.merge"
        case .webPage: "globe"
        case .message: "text.bubble"
        case .send: "paperplane"
        case .newTask: "plus.circle"
        }
    }
}

extension KeyboardShortcut {
    /// Such as ⇧⌘N, in the order macOS uses.
    var symbols: String {
        var text = ""
        if modifiers.contains(.control) { text += "⌃" }
        if modifiers.contains(.option) { text += "⌥" }
        if modifiers.contains(.shift) { text += "⇧" }
        if modifiers.contains(.command) { text += "⌘" }
        return text + keyName
    }

    private var keyName: String {
        switch key {
        case .tab: "⇥"
        case .leftArrow: "←"
        case .rightArrow: "→"
        case .upArrow: "↑"
        case .downArrow: "↓"
        default: String(key.character).uppercased()
        }
    }
}
