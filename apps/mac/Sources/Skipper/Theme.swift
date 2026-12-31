import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

extension NSColor {
    fileprivate convenience init(hex: UInt32) {
        self.init(
            srgbRed: Double(hex >> 16 & 0xff) / 255, green: Double(hex >> 8 & 0xff) / 255,
            blue: Double(hex & 0xff) / 255, alpha: 1)
    }
}

extension Color {
    /// Follows the window, so one color serves both looks.
    fileprivate init(light: UInt32, dark: UInt32) {
        self.init(
            nsColor: NSColor(name: nil) { appearance in
                NSColor(hex: appearance.isDark ? dark : light)
            })
    }

    /// A little darker than what is behind it, or a little lighter in the dark.
    fileprivate init(shade opacity: Double) {
        self.init(
            nsColor: NSColor(name: nil) { appearance in
                NSColor(white: appearance.isDark ? 1 : 0, alpha: opacity)
            })
    }
}

extension NSAppearance {
    fileprivate var isDark: Bool { bestMatch(from: [.aqua, .darkAqua]) == .darkAqua }
}

/// Whether the app is light or dark.
enum Look: String, CaseIterable, Identifiable {
    case system, light, dark

    var id: String { rawValue }

    var title: String {
        switch self {
        case .system: "Same as macOS"
        case .light: "Light"
        case .dark: "Dark"
        }
    }

    @MainActor func apply() {
        NSApplication.shared.appearance =
            switch self {
            case .system: nil
            case .light: NSAppearance(named: .aqua)
            case .dark: NSAppearance(named: .darkAqua)
            }
    }
}

/// The warm palette from the prototype, and a light one to match.
enum Theme {
    static let backdrop = Color(light: 0xece7e2, dark: 0x151210)
    static let panel = Color(light: 0xfefdfc, dark: 0x1c1917)
    static let sidebar = Color(light: 0xf5f2ee, dark: 0x231f1d)
    static let card = Color(light: 0xf7f4f1, dark: 0x292524)
    static let bubble = Color(light: 0xeae4de, dark: 0x3c3835)
    static let selection = Color(shade: 0.07)
    static let line = Color(shade: 0.10)
    static let strongLine = Color(shade: 0.20)
    static let text = Color(light: 0x1c1917, dark: 0xfafaf9)
    static let muted = Color(light: 0x655e58, dark: 0xb5afa9)
    static let track = Color(shade: 0.14)

    static let green = Color(light: 0x047857, dark: 0x34d399)
    static let blue = Color(light: 0x1d5fd1, dark: 0x7db4fb)
    static let yellow = Color(light: 0x946200, dark: 0xfbbf24)
    static let orange = Color(light: 0xb9430b, dark: 0xfb923c)
    static let purple = Color(light: 0x6d3fd6, dark: 0xb79bfa)
    static let red = Color(light: 0xc02222, dark: 0xf87171)

    /// Each agent keeps one color everywhere.
    static func agent(_ id: AgentId) -> Color {
        switch id {
        case "claude": claude
        case "codex": codex
        case "opencode": openCode
        case "pi": pi
        default: otherAgent
        }
    }

    private static let claude = Color(light: 0xb84f22, dark: 0xf0885a)
    private static let codex = Color(light: 0x1f62cc, dark: 0x6ea8fe)
    private static let openCode = Color(light: 0xa3218e, dark: 0xf0a3e0)
    private static let pi = Color(light: 0x0b6e69, dark: 0x5fd6cb)
    private static let otherAgent = Color(light: 0x6b46c1, dark: 0xc4b5fd)
}

struct PrimaryButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(Theme.panel)
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .frame(minHeight: 30)
            .background(Theme.text, in: .rect(cornerRadius: 7))
            .modifier(Pressed(isPressed: configuration.isPressed))
    }
}

struct SecondaryButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13))
            .foregroundStyle(Theme.text)
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .frame(minHeight: 30)
            .background(Color.clear, in: .rect(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Theme.strongLine))
            .contentShape(.rect)
            .modifier(Pressed(isPressed: configuration.isPressed))
    }
}

private struct Pressed: ViewModifier {
    let isPressed: Bool
    @Environment(\.isEnabled) private var isEnabled

    func body(content: Content) -> some View {
        content.opacity(isEnabled ? (isPressed ? 0.7 : 1) : 0.4)
    }
}

/// A state the user can tell apart by shape as well as by color.
enum StatusMark {
    case working, needsYou, ready, paused, inReview, waiting, done, canceled, failed

    init?(_ status: ChatStatus) {
        switch status {
        case .idle: return nil
        case .working: self = .working
        case .needsYou: self = .needsYou
        case .failed: self = .failed
        }
    }

    init(_ status: TaskStatus) {
        self =
            switch status {
            case .notStarted: .waiting
            case .working: .working
            case .needsYou: .needsYou
            case .paused: .paused
            case .inReview: .inReview
            case .readyToMerge: .ready
            case .done: .done
            case .canceled: .canceled
            }
    }

    var label: String {
        switch self {
        case .working: "Working"
        case .needsYou: "Needs you"
        case .ready: "Ready to merge"
        case .paused: "Paused"
        case .inReview: "In review"
        case .waiting: "Not started"
        case .done: "Done"
        case .canceled: "Canceled"
        case .failed: "Failed"
        }
    }
}

struct StatusIcon: View {
    let mark: StatusMark
    var size: CGFloat = 15

    var body: some View {
        image
            .frame(width: size, height: size)
            .accessibilityElement()
            .accessibilityLabel(mark.label)
            .help(mark.label)
    }

    @ViewBuilder private var image: some View {
        switch mark {
        case .working: Spinner(color: Theme.yellow)
        case .needsYou: symbol("questionmark.circle.fill", Theme.blue)
        case .ready: symbol("checkmark.circle.fill", Theme.green)
        case .paused: symbol("pause.circle", Theme.muted)
        case .inReview: symbol("arrow.triangle.pull", Theme.orange)
        case .waiting: symbol("circle.dashed", Theme.muted)
        case .done: symbol("checkmark.circle", Theme.purple)
        case .canceled: symbol("xmark.circle", Theme.muted)
        case .failed: symbol("exclamationmark.triangle.fill", Theme.red)
        }
    }

    private func symbol(_ name: String, _ color: Color) -> some View {
        Image(systemName: name)
            .resizable()
            .scaledToFit()
            .foregroundStyle(
                name.hasSuffix(".circle.fill") ? Theme.panel : color, color)
    }
}

struct Spinner: View {
    let color: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduceMotion)) { context in
            let turn = context.date.timeIntervalSinceReferenceDate
                .truncatingRemainder(dividingBy: 1.2)
            ZStack {
                Circle().stroke(color.opacity(0.3), lineWidth: 1.6)
                Circle().trim(from: 0, to: 0.25)
                    .stroke(color, style: StrokeStyle(lineWidth: 1.6, lineCap: .round))
                    .rotationEffect(.degrees(reduceMotion ? 0 : turn / 1.2 * 360))
            }
            .padding(1)
        }
    }
}

/// A row in a sidebar that acts as a button.
struct RowButton<Content: View>: View {
    var isSelected = false
    let action: () -> Void
    @ViewBuilder let content: Content
    @State private var isHovered = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) { content }
                .padding(.horizontal, 8)
                .frame(minHeight: 31)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    isSelected || isHovered ? Theme.selection : .clear,
                    in: .rect(cornerRadius: 7)
                )
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}
