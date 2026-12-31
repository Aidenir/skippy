import SwiftUI

@main
struct SkipperApp: App {
    @State private var model = AppModel()
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Skipper", id: "main") {
            MainView()
                .environment(model)
                .frame(minWidth: 760, minHeight: 480)
                .preferredColorScheme(.dark)
                .task {
                    delegate.model = model
                    Updates.shared.start(arguments: CommandLine.arguments)
                    await model.start(arguments: CommandLine.arguments)
                    await BuiltInServer.start(in: model, arguments: CommandLine.arguments)
                }
                .onOpenURL { model.openPairingLink($0.absoluteString) }
        }
        .defaultSize(width: 1440, height: 900)
        .windowToolbarStyle(.unified)
        .commands { ActionMenus(model: model) }
        // Adds its own item with ⌘, to the app menu.
        Settings {
            SettingsView()
                .environment(model)
                .preferredColorScheme(.dark)
        }
    }
}
