import Foundation
import SkipperCore
import SkipperProtocol

/// The server that comes with the app. It runs in the background, also while the app is
/// closed, and is updated together with the app. Agents work on during that.
@MainActor
enum BuiltInServer {
    static func start(in model: AppModel, arguments: [String]) async {
        // A build that someone only tries out leaves the installed server alone.
        guard !arguments.contains("--example"), isInstalled,
            let program = Bundle.main.url(forAuxiliaryExecutable: "skipper-server")
        else { return }
        do {
            // Does nothing when this version already runs, or when a newer one does.
            _ = try await run(program, ["install", "--skip-failed"])
        } catch {
            model.alert = "Skipper’s server on this Mac was not updated. \(error.localizedDescription)"
            return
        }
        // A new Mac app needs no pairing link for its own server.
        guard model.sessions.isEmpty, model.pairing?.link.isEmpty ?? true else { return }
        do {
            let text = try await run(program, ["pair"])
            guard let link = PairingLink(text.trimmingCharacters(in: .whitespacesAndNewlines))
            else { return }
            try await model.pair(with: link)
        } catch {
            model.alert = "Skipper could not connect to its server. \(error.localizedDescription)"
        }
    }

    private static var isInstalled: Bool {
        let folder = Bundle.main.bundleURL.deletingLastPathComponent().standardizedFileURL.path
        let home = FileManager.default.homeDirectoryForCurrentUser
        return ["/Applications", home.appending(path: "Applications").path].contains(folder)
    }

    /// Returns what the program printed. Throws what it complained about if it failed.
    private static func run(_ program: URL, _ arguments: [String]) async throws -> String {
        let process = Process()
        process.executableURL = program
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        let (output, errors) = (Pipe(), Pipe())
        process.standardOutput = output
        process.standardError = errors
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, any Error>) in
            process.terminationHandler = { _ in done.resume() }
            do {
                try process.run()
            } catch {
                process.terminationHandler = nil
                done.resume(throwing: error)
            }
        }
        func text(_ pipe: Pipe) throws -> String {
            String(decoding: try pipe.fileHandleForReading.readToEnd() ?? Data(), as: UTF8.self)
        }
        guard process.terminationStatus == 0 else {
            let complaint = try text(errors).trimmingPrefix("Error: ")
            throw Complaint(errorDescription: String(complaint))
        }
        return try text(output)
    }

    private struct Complaint: LocalizedError {
        let errorDescription: String?
    }
}
