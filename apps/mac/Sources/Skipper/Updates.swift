import Foundation
import Sparkle

/// Finds, checks and installs new versions of the app.
///
/// Sparkle looks every four hours, shows what is new, and only accepts what was signed
/// with Skipper's own key. The app brings the server with it, see `BuiltInServer`.
@MainActor @Observable
final class Updates {
    static let shared = Updates()

    private var controller: SPUStandardUpdaterController?

    var isAvailable: Bool { controller != nil }

    /// Does nothing without a public key, which only `build-app.sh` adds.
    func start(arguments: [String]) {
        guard controller == nil, !arguments.contains("--example"),
            Bundle.main.object(forInfoDictionaryKey: "SUPublicEDKey") != nil
        else { return }
        controller = SPUStandardUpdaterController(
            startingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil)
    }

    func check() {
        controller?.checkForUpdates(nil)
    }
}
