import AppKit
import SkipperCore
import SkipperProtocol
import SwiftTerm
import SwiftUI

typealias ShellTerminal = SkipperProtocol.Terminal

/// A shell on the server.
struct TerminalPanel: View {
    let session: ServerSession
    let terminal: ShellTerminal
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 0) {
            TerminalScreen(
                session: session, terminalId: terminal.id,
                takesFocus: model.newTerminal == terminal.id
            ) { model.newTerminal = nil }
            .padding(.leading, 10)
            .padding(.vertical, 6)
            .background(SwiftUI.Color(nsColor: ServerTerminalView.background))
            .accessibilityLabel("Terminal in \(terminal.folder)")
            if let ending { note(ending) }
        }
        .onChange(of: terminal.state, initial: true) {
            if terminal.endedWell { model.close(terminal) }
        }
    }

    private var ending: String? {
        switch terminal.state {
        case .running, .closed: nil
        case .exited(let exit):
            if let code = exit.code {
                code == 0 ? nil : "The shell ended with code \(code)."
            } else {
                "The shell was stopped."
            }
        case .lost: "The shell stopped, because the server’s computer restarted or ended it."
        }
    }

    private func note(_ text: String) -> some View {
        HStack(spacing: 10) {
            Text(text).font(.system(size: 13)).foregroundStyle(Theme.muted)
            Spacer(minLength: 8)
            Button("Close") { model.close(terminal) }.buttonStyle(SecondaryButton())
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 44)
        .background(Theme.card)
    }
}

private struct TerminalScreen: NSViewRepresentable {
    let session: ServerSession
    let terminalId: TerminalId
    let takesFocus: Bool
    let tookFocus: () -> Void

    func makeNSView(context: Context) -> ServerTerminalView {
        let view = ServerTerminalView(session: session, terminalId: terminalId)
        view.terminalDelegate = context.coordinator
        return view
    }

    func updateNSView(_ view: ServerTerminalView, context: Context) {
        guard takesFocus else { return }
        // The view is not in the window yet when it is made.
        Task {
            view.window?.makeFirstResponder(view)
            tookFocus()
        }
    }

    static func dismantleNSView(_ view: ServerTerminalView, coordinator: Coordinator) {
        view.detach()
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    /// What the view asks of the app.
    @MainActor
    final class Coordinator: @preconcurrency TerminalViewDelegate {
        /// Only web pages and mail. Another link or a path comes from the server, and would
        /// open something on this Mac.
        func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
            guard let url = URL(string: link), let scheme = url.scheme?.lowercased(),
                ["http", "https", "mailto"].contains(scheme)
            else { return }
            NSWorkspace.shared.open(url)
        }

        /// Keys, the mouse, pasted text and SwiftTerm's own answers all come here.
        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            (source as? ServerTerminalView)?.type(data)
        }

        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {}
        func setTerminalTitle(source: TerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
        func scrolled(source: TerminalView, position: Double) {}
        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    }
}

/// Draws what the server sends, and sends what the user types.
final class ServerTerminalView: TerminalView {
    private var attachment: TerminalAttachment?
    private var isShowing = false

    /// The server keeps as many lines.
    private static let scrollback = 5000

    init(session: ServerSession, terminalId: TerminalId) {
        super.init(
            frame: .zero, font: .monospacedSystemFont(ofSize: 12.5, weight: .regular),
            options: TerminalOptions(scrollback: Self.scrollback))
        // Many programs choose colors for a dark terminal, so it is dark in both looks.
        appearance = NSAppearance(named: .darkAqua)
        nativeBackgroundColor = Self.background
        nativeForegroundColor = Self.foreground
        caretColor = Self.foreground
        selectedTextBackgroundColor = NSColor.white.withAlphaComponent(0.2)
        installColors(Self.palette)
        // Many keyboards need Option to type characters such as | and {.
        optionAsMetaKey = false
        attachment = session.attach(to: terminalId) { [weak self] in self?.show($0) }
    }

    required init?(coder: NSCoder) { return nil }

    func detach() {
        attachment?.detach()
        attachment = nil
    }

    private func show(_ output: TerminalOutput) {
        isShowing = true
        defer { isShowing = false }
        if output.reset { getTerminal().resetToInitialState() }
        feed(byteArray: ArraySlice(output.bytes))
    }

    /// The server already answers what programs ask the terminal, so what SwiftTerm sends
    /// while it shows output is dropped.
    func type(_ bytes: ArraySlice<UInt8>) {
        if !isShowing { attachment?.send(Data(bytes)) }
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        // A view that is still being laid out can be too small for any text.
        guard newSize.width > 40, newSize.height > 20 else { return }
        let terminal = getTerminal()
        attachment?.resize(to: TerminalSize(columns: terminal.cols, rows: terminal.rows))
    }

    static let background = NSColor(
        srgbRed: 0x1c / 255, green: 0x19 / 255, blue: 0x17 / 255, alpha: 1)
    private static let foreground = NSColor(
        srgbRed: 0xfa / 255, green: 0xfa / 255, blue: 0xf9 / 255, alpha: 1)

    private static let palette: [SwiftTerm.Color] = [
        0x44403c, 0xf87171, 0x34d399, 0xfbbf24, 0x7db4fb, 0xb79bfa, 0x5eead4, 0xd6d3d1,
        0x78716c, 0xfca5a5, 0x6ee7b7, 0xfcd34d, 0xa5cbfd, 0xd0bcfd, 0x99f6e4, 0xfafaf9,
    ].map { (hex: UInt32) in
        SwiftTerm.Color(
            red8: UInt16(hex >> 16 & 0xff), green8: UInt16(hex >> 8 & 0xff),
            blue8: UInt16(hex & 0xff))
    }
}

extension AppModel {
    /// The chat with the terminals that are open beside it.
    func layout(of chat: Chat) -> PanelNode {
        let terminals = session?.overview.terminals ?? [:]
        return preferences.layout(for: chat.id).keeping {
            if case .terminal(let id) = $0 { terminals[id] != nil } else { true }
        }
    }

    /// Terminals that are open for this chat but not on screen, such as those from another Mac.
    func hiddenTerminals(of chat: Chat) -> [ShellTerminal] {
        let shown = Set(layout(of: chat).contents)
        return session?.overview.terminals(beside: chat)
            .filter { !shown.contains(.terminal($0.id)) } ?? []
    }

    func openTerminal(beside chat: Chat) {
        guard let session else { return }
        let size = TerminalSize.standard
        let command = Command.openTerminal(
            OpenTerminal(
                place: session.overview.terminalPlace(for: chat), columns: size.columns,
                rows: size.rows))
        openingTerminals.insert(chat.id)
        Task {
            defer { openingTerminals.remove(chat.id) }
            switch await session.perform(command) {
            case .terminalOpened(let opened):
                newTerminal = opened.terminalId
                show(.terminal(opened.terminalId), in: chat)
            case .failed(let failure): alert = failure.message
            default: break
            }
        }
    }

    /// Brings something to the front of a chat's layout, and adds it if it is not in it.
    func show(_ content: PanelContent, in chat: Chat) {
        let layout =
            switch content {
            case .chat: layout(of: chat).selecting(content)
            case .terminal(let id): layout(of: chat).adding(terminal: id)
            case .files, .file, .changes: layout(of: chat).adding(file: content)
            }
        preferences.setLayout(layout, for: chat.id)
        focusedPanels[chat.id] = content
    }

    /// The panel leaves by itself once the server has closed the terminal.
    func close(_ terminal: ShellTerminal) {
        perform(.closeTerminal(CloseTerminal(terminalId: terminal.id)))
    }

    /// Closing stops what runs in the terminal, so that takes a second yes.
    func confirmClose(_ id: TerminalId) {
        guard let terminal = session?.overview.terminals[id] else { return }
        guard terminal.state == .running else { return close(terminal) }
        confirmation = Confirmation(
            title: "Close “\(terminal.name)”?",
            message: "Whatever is running in this terminal stops.", button: "Close"
        ) { [weak self] in self?.close(terminal) }
    }
}
