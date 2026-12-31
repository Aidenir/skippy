import SwiftUI

/// All keys the app knows, in the order of the menus.
struct ShortcutsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ListPage(isEmpty: false, emptyText: "") {
            CardBox {
                heading("Message box")
                row("Send", model.preferences.returnStartsLine ? "⌘↩" : "↩ or ⌘↩")
                row("New line", model.preferences.returnStartsLine ? "↩" : "⇧↩ or ⌥↩")
                row("Name a file", "@")
                row("Give a command", "/")
            }
            ForEach(AppAction.Menu.allCases) { menu in
                let actions = AppAction.allCases.filter { $0.menu == menu && $0.shortcut != nil }
                if !actions.isEmpty {
                    CardBox {
                        heading(menu.rawValue)
                        ForEach(actions) { action in
                            row(
                                action.title(in: model).replacing("…", with: ""),
                                action.shortcut?.symbols ?? "")
                        }
                    }
                }
            }
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text).font(.system(size: 14, weight: .semibold)).accessibilityAddTraits(.isHeader)
    }

    private func row(_ name: String, _ keys: String) -> some View {
        HStack(spacing: 8) {
            Text(name)
            Spacer(minLength: 8)
            Text(keys).foregroundStyle(Theme.muted)
        }
        .font(.system(size: 13))
        .accessibilityElement(children: .combine)
    }
}
