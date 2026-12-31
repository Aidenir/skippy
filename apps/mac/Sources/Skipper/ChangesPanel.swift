import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// What changed in the code, to read and to comment on.
struct ChangesPanel: View {
    let changes: CodeChanges
    let session: ServerSession
    let chat: Chat
    private var name: String { session.overview.name(of: changes.source) }

    /// Those whose lines are not on screen, because the file is closed or has changed since.
    private var elsewhere: [LineComment] {
        changes.comments.filter { changes.line(for: $0) == nil }
    }

    /// The same for the one that is being written.
    private var draftElsewhere: LineComment? {
        changes.draft.flatMap { changes.line(for: $0) == nil ? $0 : nil }
    }

    var body: some View {
        VStack(spacing: 0) {
            PanelBar(title: summary, help: name) {
                Button("Read the changes again", systemImage: "arrow.clockwise") {
                    Task { await changes.reload() }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .foregroundStyle(Theme.muted)
                .help("Read the changes again")
            }
            if let failure = changes.failure { PanelNote(text: failure, isBad: true) {} }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0, pinnedViews: .sectionHeaders) {
                    if !elsewhere.isEmpty || draftElsewhere != nil { loose }
                    if let files = changes.files {
                        if files.isEmpty { note("Nothing has changed.") }
                        ForEach(files, id: \.path) { file in
                            Section {
                                if changes.open.contains(file.path) { content(of: file) }
                            } header: {
                                FileHeader(changes: changes, file: file, chat: chat)
                            }
                        }
                        if changes.hasMore { note("There are more files than fit here.") }
                    } else if changes.failure == nil {
                        ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(20)
                    }
                }
            }
            if !changes.comments.isEmpty || changes.draft != nil { sendBar }
        }
        .modifier(KeepsUp(chat: chat) { await changes.reload() })
    }

    private var summary: String {
        guard let files = changes.files else { return name }
        let count = files.count == 1 ? "1 file" : "\(files.count) files"
        return "\(count) changed in \(name)"
    }

    private var loose: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(elsewhere) { comment in
                CommentCard(changes: changes, comment: comment, showsPath: true)
            }
            if let draft = draftElsewhere { CommentEditor(changes: changes, draft: draft, showsPath: true) }
        }
        .padding(14)
    }

    @ViewBuilder private func content(of file: ChangedFile) -> some View {
        switch changes.content(of: file.path) {
        case .loading:
            ProgressView().controlSize(.small).frame(maxWidth: .infinity).padding(14)
        case .note(let text): note(text)
        case .parts(let parts):
            let comments = Dictionary(
                grouping: changes.comments.filter { $0.path == file.path }
            ) { changes.line(for: $0)?.id ?? -1 }
            let draft = changes.draft.flatMap { $0.path == file.path ? $0 : nil }
            let draftLine = draft.flatMap { changes.line(for: $0)?.id }
            // Counted from its last line, because changes above it can have moved it.
            let marked = draftLine.map { ($0 - (draft?.lines.count ?? 1) + 1)...$0 }
            ForEach(parts) { part in
                partHeading(part)
                ForEach(part.lines) { line in
                    VStack(alignment: .leading, spacing: 0) {
                        LineRow(line: line, isMarked: marked?.contains(line.id) ?? false) {
                            changes.comment(
                                on: line, in: file.path,
                                extends: NSEvent.modifierFlags.contains(.shift))
                        }
                        ForEach(comments[line.id] ?? []) { comment in
                            CommentCard(changes: changes, comment: comment, showsPath: false)
                                .padding(.horizontal, 14).padding(.vertical, 6)
                        }
                        if let draft, draftLine == line.id {
                            CommentEditor(changes: changes, draft: draft, showsPath: false)
                                .padding(.horizontal, 14).padding(.vertical, 6)
                        }
                    }
                }
            }
        }
    }

    private func partHeading(_ part: DiffPart) -> some View {
        let first = part.lines.first.flatMap { $0.newNumber ?? $0.oldNumber } ?? 0
        return Text(part.heading.map { "Line \(first), in \($0)" } ?? "Line \(first)")
            .font(.system(size: 11)).foregroundStyle(Theme.muted)
            .lineLimit(1).truncationMode(.tail)
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, minHeight: 26, alignment: .leading)
            .background(Theme.sidebar)
    }

    private func note(_ text: String) -> some View {
        Text(text).font(.system(size: 13)).foregroundStyle(Theme.muted)
            .fixedSize(horizontal: false, vertical: true)
            .padding(14)
    }

    private var sendBar: some View {
        let hasDraft = changes.draft?.text.contains { !$0.isWhitespace } ?? false
        let count = changes.comments.count + (hasDraft ? 1 : 0)
        return HStack(spacing: 10) {
            Text(count == 1 ? "1 comment, not sent yet" : "\(count) comments, not sent yet")
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
            Spacer(minLength: 8)
            Button("Send to \(session.name(ofAgent: chat.agentId))") {
                changes.send(to: chat.id, about: name)
            }
            .buttonStyle(PrimaryButton())
            .disabled(count == 0 || session.status != .online)
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 50)
        .overlay(alignment: .top) { Rectangle().fill(Theme.line).frame(height: 1) }
    }
}

private struct FileHeader: View {
    let changes: CodeChanges
    let file: ChangedFile
    let chat: Chat
    @Environment(AppModel.self) private var model

    private var isOpen: Bool { changes.open.contains(file.path) }

    /// The file in the chat's folder. Another worktree of the task can have a file with the same
    /// name, so this one's folder counts. Only a folder has files to open, not a pull request.
    private var openable: String? {
        guard case .worktree(let id) = changes.source, file.kind != .deleted,
            let folder = model.session?.overview.worktrees[id]?.folder
        else { return nil }
        return FileMention("\(folder)/\(file.path)", in: chat.folder)?.path
    }

    var body: some View {
        HStack(spacing: 10) {
            Button {
                Task { await changes.toggle(file.path) }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                        .foregroundStyle(Theme.muted)
                    Text(file.path).font(.system(size: 13)).lineLimit(1).truncationMode(.head)
                    if let label {
                        Text(label).font(.system(size: 11)).foregroundStyle(Theme.muted)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    if let added = file.addedLines, added > 0 {
                        Text("+\(added)").foregroundStyle(Theme.green)
                            .accessibilityLabel("\(added) added")
                    }
                    if let removed = file.removedLines, removed > 0 {
                        Text("−\(removed)").foregroundStyle(Theme.red)
                            .accessibilityLabel("\(removed) removed")
                    }
                }
                .font(.system(size: 12))
                .frame(maxHeight: .infinity)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityValue(isOpen ? "Open" : "Closed")
            .help(file.oldPath.map { "\(file.path), before \($0)" } ?? file.path)
            if let openable {
                Button("Open \(fileName(file.path))", systemImage: "square.and.pencil") {
                    model.openFile(openable, in: chat)
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .font(.system(size: 12))
                .foregroundStyle(Theme.muted)
                .help("Open this file")
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 36)
        .background(Theme.card)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
    }

    private var label: String? {
        let kind: String? =
            switch file.kind {
            case .added: "New"
            case .modified: nil
            case .deleted: "Deleted"
            case .renamed: "Renamed"
            }
        let all = [kind, file.uncommitted ? "Not committed" : nil].compactMap(\.self)
        return all.isEmpty ? nil : all.joined(separator: ", ")
    }
}

/// A line. A click starts a comment on it, and one with Shift takes in the lines between.
private struct LineRow: View {
    let line: DiffLine
    let isMarked: Bool
    let comment: () -> Void
    @State private var isHovered = false

    /// One endless line, as in files made by a program, would keep the app busy.
    private static let mostCharacters = 2000

    var body: some View {
        Button(action: comment) {
            HStack(alignment: .firstTextBaseline, spacing: 0) {
                number(line.oldNumber)
                number(line.newNumber)
                Text(sign).foregroundStyle(color).frame(width: 20)
                Text(text)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .font(.system(size: 12, design: .monospaced))
            .padding(.vertical, 2)
            .padding(.trailing, 14)
            .background(background)
            .overlay { if isHovered { Theme.selection } }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .help("Click to comment. Hold Shift to choose several lines.")
        .accessibilityLabel(spoken)
        .accessibilityHint("Starts a comment on this line")
        .contextMenu {
            Button("Copy Line") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(line.text, forType: .string)
            }
        }
    }

    private func number(_ number: Int?) -> some View {
        Text(number.map(String.init) ?? "")
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(Theme.muted)
            .frame(width: 42, alignment: .trailing)
    }

    private var text: String {
        let short = line.text.count > Self.mostCharacters
            ? String(line.text.prefix(Self.mostCharacters)) + "…" : line.text
        return short.isEmpty ? " " : short.replacing("\t", with: "    ")
    }

    private var sign: String {
        switch line.kind {
        case .unchanged: " "
        case .added: "+"
        case .removed: "−"
        }
    }

    private var color: Color {
        switch line.kind {
        case .unchanged: Theme.muted
        case .added: Theme.green
        case .removed: Theme.red
        }
    }

    private var background: Color {
        if isMarked { return Theme.blue.opacity(0.22) }
        return line.kind == .unchanged ? .clear : color.opacity(0.12)
    }

    private var spoken: String {
        let number = line.newNumber ?? line.oldNumber ?? 0
        return switch line.kind {
        case .unchanged: "Line \(number): \(line.text)"
        case .added: "Added line \(number): \(line.text)"
        case .removed: "Removed line \(number): \(line.text)"
        }
    }
}

private struct CommentCard: View {
    let changes: CodeChanges
    let comment: LineComment
    let showsPath: Bool

    var body: some View {
        CardBox {
            CommentPlace(comment: comment, showsPath: showsPath)
            Text(comment.text).font(.system(size: 13)).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                Button("Edit") { changes.edit(comment) }
                Button("Remove") { changes.remove(comment) }
            }
            .buttonStyle(.link)
            .font(.system(size: 12))
        }
    }
}

private struct CommentPlace: View {
    let comment: LineComment
    let showsPath: Bool

    var body: some View {
        Text(showsPath ? "\(comment.path), \(comment.place)" : "On \(comment.place)")
            .font(.system(size: 12)).foregroundStyle(Theme.muted)
            .lineLimit(1).truncationMode(.head)
    }
}

private struct CommentEditor: View {
    let changes: CodeChanges
    let draft: LineComment
    let showsPath: Bool
    @FocusState private var isFocused: Bool

    private var text: Binding<String> {
        Binding {
            changes.draft?.text ?? ""
        } set: {
            changes.draft?.text = $0
        }
    }

    var body: some View {
        CardBox {
            CommentPlace(comment: draft, showsPath: showsPath)
            TextField("What should change here?", text: text, axis: .vertical)
                .textFieldStyle(.plain)
                .font(.system(size: 13))
                .lineLimit(2...12)
                .focused($isFocused)
            HStack(spacing: 8) {
                Button("Add comment") { changes.finishDraft() }
                    .buttonStyle(SecondaryButton())
                    .keyboardShortcut(.return)
                    .disabled(!draft.text.contains { !$0.isWhitespace })
                Button("Cancel") { changes.cancelDraft() }
                    .buttonStyle(SecondaryButton())
            }
        }
        // The keyboard follows to each new comment.
        .task(id: draft.id) { isFocused = true }
    }
}

/// Opens the changes of a task or a pull request.
struct ShowChangesButton: View {
    let source: ChangesSource
    /// Whose chat they open in. Without one, it is the chat on screen.
    var task: ProjectTask?
    var title = "Show code changes"
    @Environment(AppModel.self) private var model

    var body: some View {
        Button(title) { model.showChanges(source, of: task) }
            .buttonStyle(.link)
            .font(.system(size: 12))
    }
}

extension Overview {
    /// Such as `pull request #31` or `shop`.
    func name(of source: ChangesSource) -> String {
        switch source {
        case .pullRequest(let id):
            pullRequests[id].map { "pull request #\($0.number)" } ?? "a pull request"
        case .worktree(let id):
            worktrees[id].flatMap { repositories[$0.repositoryId]?.name } ?? "a folder"
        }
    }
}

extension AppModel {
    func changes(_ source: ChangesSource, in chat: Chat) -> CodeChanges? {
        guard let session else { return nil }
        if let known = changes[chat.id]?[source] {
            known.session = session
            return known
        }
        let new = CodeChanges(source: source, session: session)
        changes[chat.id, default: [:]][source] = new
        return new
    }

    /// Beside the chat of the task, because that is where its agent reads the comments.
    func showChanges(_ source: ChangesSource, of task: ProjectTask?) {
        let ofTask = task.flatMap { session?.overview.chats(of: $0.id).first }
        guard let chat = ofTask ?? self.chat else {
            alert = "These changes have no chat to open in."
            return
        }
        destination = .chat(chat.id)
        show(.changes(source), in: chat)
    }

    /// For taking pictures: a pull request with a comment on it.
    func showExampleChanges() async {
        guard let overview = session?.overview,
            let pull = overview.pullRequests.values.first(where: { $0.number == 31 })
        else { return }
        showChanges(.pullRequest(pull.id), of: pull.taskId.flatMap { overview.tasks[$0] })
        guard let chat, let changes = changes(.pullRequest(pull.id), in: chat) else { return }
        // The panel reads them.
        for _ in 0..<50 {
            if let first = changes.files?.first, case .parts = changes.content(of: first.path) { break }
            try? await Task.sleep(for: .milliseconds(100))
        }
        guard let path = changes.files?.first?.path,
            case .parts(let parts) = changes.content(of: path),
            let line = parts.first?.lines.last(where: { $0.kind == .added })
        else { return }
        changes.comment(on: line, in: path)
        changes.draft?.text = "Round this down, so that nobody gets a cent too much."
        changes.finishDraft()
    }
}
