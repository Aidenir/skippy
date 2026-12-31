import SwiftUI

/// All keys the app knows, in the order of the menus.
struct ShortcutsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Form {
            Section("Message Box") {
                row("Send", model.preferences.returnStartsLine ? "⌘↩" : "↩ or ⌘↩")
                row("New line", model.preferences.returnStartsLine ? "↩" : "⇧↩ or ⌥↩")
                row("Name a file", "@")
                row("Give a command", "/")
            }
            ForEach(AppAction.Menu.allCases) { menu in
                let actions = AppAction.allCases.filter { $0.menu == menu && $0.shortcut != nil }
                if !actions.isEmpty {
                    Section(menu.rawValue) {
                        ForEach(actions) { action in
                            row(
                                action.title(in: model).replacing("…", with: ""),
                                action.shortcut?.symbols ?? "")
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }

    private func row(_ name: String, _ keys: String) -> some View {
        LabeledContent(name, value: keys)
    }
}
