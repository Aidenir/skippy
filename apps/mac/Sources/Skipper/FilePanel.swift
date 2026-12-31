import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI
import UniformTypeIdentifiers

/// The files in the chat's folder.
struct FileListPanel: View {
    let files: ChatFiles
    let chat: Chat
    @Environment(AppModel.self) private var model

    /// Skipper names the folders it makes after long numbers, which say nothing to a person.
    private var owner: Project? { model.session?.overview.project(of: chat) }

    var body: some View {
        VStack(spacing: 0) {
            PanelBar(title: owner?.name ?? files.folder, help: files.folder) {
                if model.session?.server.isLocal == true {
                    Button("Show in Finder") {
                        model.showInFinder(URL(filePath: files.folder))
                    }
                    .buttonStyle(.plain)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.muted)
                }
                Button("Read the folder again", systemImage: "arrow.clockwise") {
                    Task { await files.reload() }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .foregroundStyle(Theme.muted)
                .help("Read the folder again")
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if let rows = files.rows {
                        ForEach(rows) { row($0) }
                    } else {
                        ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(20)
                    }
                }
                .padding(8)
            }
        }
        .modifier(KeepsUp(chat: chat) { await files.reload() })
    }

    @ViewBuilder private func row(_ row: ChatFiles.Row) -> some View {
        let indent = CGFloat(min(row.depth, 12)) * 16
        switch row.kind {
        case .note:
            Text(row.name).font(.system(size: 13)).foregroundStyle(Theme.muted)
                .padding(.leading, 8 + 38 + indent).frame(minHeight: 31)
        case .folder(let isOpen):
            RowButton {
                Task { await files.toggle(row.path) }
            } content: {
                label(row.name, "folder", indent: indent) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                }
            }
            .accessibilityValue(isOpen ? "Open" : "Closed")
        case .file:
            RowButton {
                model.openFile(row.path, in: chat)
            } content: {
                label(row.name, "doc", indent: indent) { EmptyView() }
            }
        }
    }

    private func label(
        _ name: String, _ symbol: String, indent: CGFloat, @ViewBuilder arrow: () -> some View
    ) -> some View {
        HStack(spacing: 8) {
            ZStack { arrow() }.frame(width: 10).foregroundStyle(Theme.muted)
            Image(systemName: symbol).frame(width: 16).foregroundStyle(Theme.muted)
            Text(name).font(.system(size: 13)).lineLimit(1).truncationMode(.middle)
        }
        .padding(.leading, indent)
    }
}

/// A file, to read and edit.
struct FilePanel: View {
    let document: OpenFile
    let chat: Chat
    let session: ServerSession
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 0) {
            PanelBar(title: document.path) {
                if document.state == .text {
                    Button(document.isSaving ? "Saving…" : "Save") { model.saveFile(document) }
                        .buttonStyle(SecondaryButton())
                        .disabled(!document.isEdited || document.isSaving)
                        .help("Save this file on the server (⌘S)")
                }
                if session.server.isLocal {
                    OpenElsewhere(file: URL(filePath: chat.folder).appending(path: document.path))
                }
            }
            if let failure = document.failure {
                PanelNote(text: "Not saved. \(failure)", isBad: true) {}
            }
            if let conflict = document.conflict { explain(conflict) }
            content
        }
        .modifier(KeepsUp(chat: chat) { await document.reload() })
    }

    @ViewBuilder private var content: some View {
        switch document.state {
        case .loading: message { ProgressView().controlSize(.small) }
        case .binary: message { Text("This file is not text, so it cannot be edited here.") }
        case .tooLarge: message { Text("This file is too large to edit here.") }
        case .failed(let failure): message { Text(failure) }
        case .text:
            // The editor stays in the same place when the other version joins it.
            HStack(spacing: 0) {
                VStack(spacing: 0) {
                    if theirs != nil { heading("Yours") }
                    FileEditor(document: document)
                }
                if let theirs {
                    Rectangle().fill(Theme.line).frame(width: 1)
                    VStack(spacing: 0) {
                        heading("On the server now")
                        CodeReader(text: theirs.text, path: document.path)
                    }
                }
            }
        }
    }

    private var theirs: TextFile? {
        if case .changed(let theirs) = document.conflict { theirs } else { nil }
    }

    private func message(@ViewBuilder _ content: () -> some View) -> some View {
        content()
            .font(.system(size: 13))
            .foregroundStyle(Theme.muted)
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func heading(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(Theme.muted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14)
            .frame(height: 30)
            .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder private func explain(_ conflict: OpenFile.Conflict) -> some View {
        switch conflict {
        case .changed:
            PanelNote(text: "Not saved, because this file changed while you were editing it.") {
                Button("Use theirs") { document.takeTheirs() }.buttonStyle(SecondaryButton())
                Button("Save mine") { Task { await document.keepMine() } }
                    .buttonStyle(PrimaryButton())
            }
        case .gone:
            PanelNote(text: "Not saved, because this file is not there any more.") {
                Button("Create it again") { Task { await document.keepMine() } }
                    .buttonStyle(PrimaryButton())
            }
        case .unreadable:
            PanelNote(
                text: "Not saved, because this file is now something that cannot be edited here."
            ) {}
        }
    }
}

/// Reads again whenever an agent or another app can have changed something.
struct KeepsUp: ViewModifier {
    let chat: Chat
    let reload: @MainActor () async -> Void
    @Environment(AppModel.self) private var model

    private struct Moment: Equatable {
        let chat: ChatStatus
        let isOnline: Bool
    }

    func body(content: Content) -> some View {
        content
            .task(id: Moment(chat: chat.status, isOnline: model.session?.status == .online)) {
                await reload()
            }
            .onReceive(
                NotificationCenter.default.publisher(
                    for: NSApplication.didBecomeActiveNotification)
            ) { _ in
                Task { await reload() }
            }
    }
}

/// The line on top of a panel.
struct PanelBar<Buttons: View>: View {
    let title: String
    var help: String?
    @ViewBuilder let buttons: Buttons

    var body: some View {
        HStack(spacing: 10) {
            Text(title)
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
                .lineLimit(1).truncationMode(.head).help(help ?? title)
                .textSelection(.enabled)
            Spacer(minLength: 8)
            buttons
        }
        .padding(.horizontal, 14)
        .frame(height: 44)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
    }
}

struct PanelNote<Buttons: View>: View {
    let text: String
    var isBad = false
    @ViewBuilder let buttons: Buttons

    var body: some View {
        HStack(spacing: 10) {
            Text(text).font(.system(size: 13)).foregroundStyle(isBad ? Theme.red : Theme.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            buttons
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: 46)
        .background(Theme.card)
    }
}

/// Opens the file in another editor on this Mac.
private struct OpenElsewhere: View {
    let file: URL
    @Environment(AppModel.self) private var model

    /// Apps for source code. The file's own app could run a script instead of showing it.
    private static let editors: [URL] = {
        let types = [UTType.sourceCode, .plainText]
        var found: [URL] = []
        for app in types.flatMap({ NSWorkspace.shared.urlsForApplications(toOpen: $0) })
        where !found.contains(app) {
            found.append(app)
        }
        return found
    }()

    private var editor: URL? {
        Self.editors.first { $0.path == model.preferences.editor }
            ?? NSWorkspace.shared.urlForApplication(toOpen: .plainText)
    }

    var body: some View {
        if let editor {
            Menu("Open in \(name(editor))") {
                ForEach(Self.editors, id: \.self) { app in
                    Button(name(app)) {
                        model.preferences.editor = app.path
                        open(with: app)
                    }
                }
                Divider()
                Button("Show in Finder") { model.showInFinder(file) }
            } primaryAction: {
                open(with: editor)
            }
            .fixedSize()
        }
    }

    private func name(_ app: URL) -> String { app.deletingPathExtension().lastPathComponent }

    private func open(with app: URL) {
        guard model.isHere(file) else { return }
        Task {
            do {
                _ = try await NSWorkspace.shared.open(
                    [file], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration())
            } catch {
                model.alert = error.localizedDescription
            }
        }
    }
}

extension AppModel {
    /// Selects it in its folder. That never opens or runs it.
    func showInFinder(_ url: URL) {
        if isHere(url) { NSWorkspace.shared.activateFileViewerSelecting([url]) }
    }

    /// Tells the user if it is not.
    fileprivate func isHere(_ url: URL) -> Bool {
        if FileManager.default.fileExists(atPath: url.path) { return true }
        alert = "\(url.path) is not on this Mac."
        return false
    }

    func files(of chat: Chat) -> ChatFiles? {
        guard let session else { return nil }
        if let files = files[chat.id], files.session === session { return files }
        let new = ChatFiles(session: session, chat: chat)
        files[chat.id] = new
        return new
    }

    /// The file in front of the chat on screen.
    var frontDocument: OpenFile? {
        guard let chat, let path = layout(of: chat).frontFile(focused: focusedPanels[chat.id])
        else { return nil }
        return files(of: chat)?.document(path)
    }

    func openFile(_ path: String, line: Int? = nil, in chat: Chat) {
        files(of: chat)?.document(path).goesToLine = line
        show(.file(path), in: chat)
    }

    /// Opens a file that a message in the chat on screen names. What an agent writes cannot
    /// lead outside the chat's folder.
    func openFile(named text: String) {
        guard let chat, let session, let files = files(of: chat) else { return }
        guard let file = FileMention(text, in: chat.folder) else {
            alert = "\(text) is outside the folder of this chat."
            return
        }
        // An agent can also mean a path in the worktree of its task.
        let worktrees = session.overview.worktrees.values
            .filter { $0.taskId != nil && $0.taskId == chat.taskId }
            .compactMap { FileMention($0.folder, in: chat.folder)?.path }
        Task {
            let path = await files.find(file.path, under: worktrees.sorted())
            openFile(path, line: file.line, in: chat)
        }
    }

    func saveFile(_ document: OpenFile) {
        Task { await document.save() }
    }

    /// Takes a file, the list of files, or changes off the screen.
    func close(_ content: PanelContent, in chat: Chat) {
        let leave: @MainActor () -> Void = { [weak self] in
            guard let self else { return }
            if case .file(let path) = content { files(of: chat)?.forget(path) }
            let before = layout(of: chat)
            closedPanels[chat.id, default: []].append(ClosedPanel(content: content, layout: before))
            preferences.setLayout(before.keeping { $0 != content }, for: chat.id)
        }
        guard case .file(let path) = content, let document = files(of: chat)?.document(path),
            document.isEdited
        else { return leave() }
        confirmation = Confirmation(
            title: "Close “\(document.name)” without saving?",
            message: "What you changed since the last save is lost.",
            button: "Close Without Saving", run: leave)
    }
}

/// Asks before the app quits with files that are not saved.
final class AppDelegate: NSObject, NSApplicationDelegate {
    weak var model: AppModel?

    /// Before the first window shows, so that it does not change color in front of the user.
    func applicationWillFinishLaunching(_ notification: Notification) {
        Preferences().look.apply()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let unsaved = model?.files.values.flatMap(\.unsaved) ?? []
        guard let first = unsaved.first else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText =
            unsaved.count == 1
            ? "Quit without saving “\(first.name)”?"
            : "Quit without saving \(unsaved.count) files?"
        alert.informativeText = "What you changed since the last save is lost."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Quit Without Saving").hasDestructiveAction = true
        return alert.runModal() == .alertFirstButtonReturn ? .terminateCancel : .terminateNow
    }
}
