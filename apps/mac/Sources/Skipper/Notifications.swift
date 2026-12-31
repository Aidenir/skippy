import AppKit
import SkipperCore
import SwiftUI
import UserNotifications

/// Tells the user what happened in a chat that is not on screen.
@MainActor
final class Notifications: NSObject, UNUserNotificationCenterDelegate {
    /// Where chats are shown. The settings can be open without it.
    weak var window: NSWindow?
    /// Brings that window back after it was closed.
    var openWindow: () -> Void = {}
    private weak var model: AppModel?
    /// Missing when the app runs without its bundle, where macOS has no notifications.
    private let center: UNUserNotificationCenter? =
        Bundle.main.bundleIdentifier == nil ? nil : .current()

    func start(in model: AppModel) {
        self.model = model
        center?.delegate = self
    }

    /// macOS only asks the user the first time.
    func askForPermission() {
        // The answer comes on another thread, and the app needs nothing from it.
        center?.requestAuthorization(options: [.alert, .sound]) { @Sendable _, _ in }
    }

    func show(_ news: News, from session: ServerSession) {
        guard let center, let model, model.preferences.notifies, !isOnScreen(news, session)
        else { return }
        let content = UNMutableNotificationContent()
        content.title = news.title
        content.body = news.text
        if model.preferences.playsSound { content.sound = .default }
        content.userInfo = ["server": session.server.id.uuidString]
        if case .chat(let id) = news.place {
            content.threadIdentifier = id
            content.userInfo["chat"] = id
        }
        let request = UNNotificationRequest(
            identifier: UUID().uuidString, content: content, trigger: nil)
        center.add(request, withCompletionHandler: nil)
    }

    private func isOnScreen(_ news: News, _ session: ServerSession) -> Bool {
        guard let model, NSApplication.shared.isActive, model.session === session,
            let window, window.isVisible, window.occlusionState.contains(.visible)
        else { return false }
        switch news.place {
        case .chat(let id): return model.destination == .chat(id)
        case .needsYou: return model.destination == .needsYou
        }
    }

    // Without this, macOS shows nothing while the app is in front.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        done([.banner, .sound])
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler done: @escaping () -> Void
    ) {
        let info = response.notification.request.content.userInfo
        let server = (info["server"] as? String).flatMap { UUID(uuidString: $0) }
        let chat = info["chat"] as? String
        Task { @MainActor in open(server, chat) }
        done()
    }

    private func open(_ serverId: UUID?, _ chatId: String?) {
        guard let model,
            let session = model.sessions.first(where: { $0.server.id == serverId })
        else { return }
        openWindow()
        NSApplication.shared.activate()
        model.select(session.server)
        model.destination = chatId.map { .chat($0) } ?? .needsYou
    }
}

/// Finds out which window a view is in.
struct WindowReader: NSViewRepresentable {
    let found: (NSWindow) -> Void

    func makeNSView(context: Context) -> ReaderView {
        let view = ReaderView()
        view.found = found
        return view
    }

    func updateNSView(_ view: ReaderView, context: Context) { view.found = found }

    final class ReaderView: NSView {
        var found: ((NSWindow) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window { found?(window) }
        }
    }
}
