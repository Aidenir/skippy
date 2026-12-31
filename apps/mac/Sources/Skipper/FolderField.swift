import SkipperCore
import SkipperProtocol
import SwiftUI

/// A field for a folder on the server, with a list of matches below it.
///
/// The arrows go through the list, Return chooses, and Tab goes on inside a folder.
struct FolderField: View {
    let session: ServerSession
    @Binding var text: String
    var prompt = "Search, or type a path"
    var repositoriesOnly = false
    /// True while Return would choose from the list, so that a sheet can leave the key alone.
    var isChoosing: Binding<Bool> = .constant(false)
    /// Looks like other fields of macOS, for the settings window.
    var isNative = false
    let choose: (String) -> Void

    @FocusState private var isFocused: Bool
    @State private var found: [Folder] = []
    @State private var failure: String?
    @State private var highlighted: Int?
    /// What was chosen last. The list stays closed until something else is typed.
    @State private var chosen: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            field
                .focused($isFocused)
                .onSubmit { submit() }
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
                .onKeyPress(.tab) { goInside() }
                .onKeyPress(.return) { chooseHighlighted() }
            if isOpen { list }
            if isFocused, let failure {
                Text(failure).font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
        }
        .onChange(of: highlighted) { isChoosing.wrappedValue = highlighted != nil }
        .onChange(of: isFocused) { if !isFocused { highlighted = nil } }
        .task(id: Search(text: text, isFocused: isFocused, repositoriesOnly: repositoriesOnly)) {
            await find()
        }
    }

    @ViewBuilder private var field: some View {
        // A form would show the title beside the field.
        let field = TextField(prompt, text: $text, prompt: Text(prompt)).labelsHidden()
        if isNative {
            field.textFieldStyle(.roundedBorder)
        } else {
            field.modifier(FieldBox())
        }
    }

    private struct Search: Equatable {
        let text: String
        let isFocused: Bool
        let repositoriesOnly: Bool
    }

    private var isOpen: Bool {
        // A list with only what is already in the field helps nobody.
        // The settings window focuses its first field by itself, which asks for no list yet.
        if isNative, text.isEmpty { return false }
        return isFocused && !found.isEmpty && text != chosen && found.map(\.path) != [text]
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(Array(found.enumerated()), id: \.element.path) { index, folder in
                        RowButton(
                            isSelected: index == highlighted, action: { pick(folder) }
                        ) {
                            Image(systemName: folder.isRepository ? "arrow.triangle.branch" : "folder")
                                .foregroundStyle(Theme.muted).frame(width: 16)
                            Text(folder.name).lineLimit(1).layoutPriority(1)
                            Text(folder.parent)
                                .foregroundStyle(Theme.muted)
                                .lineLimit(1).truncationMode(.head)
                            Spacer(minLength: 0)
                        }
                        .accessibilityLabel(folder.path)
                    }
                }
                .padding(4)
            }
            .frame(height: min(CGFloat(found.count) * 32 + 8, 200))
            .onChange(of: highlighted) {
                if let highlighted, found.indices.contains(highlighted) {
                    proxy.scrollTo(found[highlighted].path)
                }
            }
        }
        .font(.system(size: 13))
        .background(Theme.panel, in: .rect(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.strongLine))
    }

    // MARK: Keys

    private func move(_ step: Int) -> KeyPress.Result {
        guard isOpen else { return .ignored }
        let next = highlighted.map { $0 + step } ?? (step > 0 ? 0 : found.count - 1)
        highlighted = min(max(next, 0), found.count - 1)
        return .handled
    }

    private func goInside() -> KeyPress.Result {
        guard isOpen, let folder = target else { return .ignored }
        text = folder.path + "/"
        return .handled
    }

    private func chooseHighlighted() -> KeyPress.Result {
        guard isOpen, highlighted != nil, let folder = target else { return .ignored }
        pick(folder)
        return .handled
    }

    /// The highlighted folder, or else the first.
    private var target: Folder? {
        let index = highlighted ?? 0
        return found.indices.contains(index) ? found[index] : nil
    }

    private func pick(_ folder: Folder) {
        close(with: folder.path)
    }

    private func submit() {
        let path = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if !path.isEmpty { close(with: path) }
    }

    private func close(with path: String) {
        chosen = path
        text = path
        highlighted = nil
        choose(path)
    }

    // MARK: Matches

    private func find() async {
        guard isFocused, text != chosen else { return }
        // Waits for a pause in the typing.
        try? await Task.sleep(for: .milliseconds(120))
        if Task.isCancelled { return }
        let result = await session.findFolders(text, repositoriesOnly: repositoriesOnly)
        if Task.isCancelled { return }
        highlighted = nil
        switch result {
        case .success(let folders):
            found = folders
            failure = nil
        case .failure(let problem):
            found = []
            failure = problem.message
        }
    }
}
