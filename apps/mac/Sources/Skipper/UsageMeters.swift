import SkipperCore
import SwiftUI

/// Both limits of each subscription: the ring is the week and the bar is the session.
/// The white mark shows how much of the period has passed.
struct UsageMeters: View {
    let usage: [AgentUsage]

    var body: some View {
        TimelineView(.everyMinute) { context in
            VStack(spacing: 6) {
                ForEach(usage) { UsageMeter(usage: $0, now: context.date) }
            }
        }
    }
}

private struct UsageMeter: View {
    let usage: AgentUsage
    let now: Date

    private var color: Color { Theme.agent(usage.agentId) }

    var body: some View {
        HStack(spacing: 10) {
            ring
            VStack(alignment: .leading, spacing: 2) {
                line {
                    Circle().fill(color).frame(width: 6, height: 6)
                    Text(usage.name).font(.system(size: 11, weight: .medium))
                } trailing: {
                    if usage.usesPaidExtra {
                        Text("Costs extra now").foregroundStyle(Theme.orange)
                    } else {
                        Text(resets("Week resets", usage.week) ?? "no weekly limit")
                    }
                }
                line {
                    Text("Session").foregroundStyle(Theme.muted)
                    if let session = usage.session { Text(percent(session)) }
                } trailing: {
                    Text(resets("resets", usage.session) ?? "no limit")
                }
                if let session = usage.session { bar(session) }
            }
            .font(.system(size: 10))
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 6)
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(color.opacity(0.38)))
        .accessibilityElement(children: .combine)
    }

    private func line(
        @ViewBuilder leading: () -> some View, @ViewBuilder trailing: () -> some View
    ) -> some View {
        HStack(spacing: 5) {
            leading()
            Spacer(minLength: 0)
            trailing().foregroundStyle(Theme.muted)
        }
        .lineLimit(1)
    }

    private var ring: some View {
        let used = usage.week?.used ?? 0
        return ZStack {
            Circle().stroke(Theme.track, lineWidth: 2.6)
            Circle().trim(from: 0, to: used)
                .stroke(color, lineWidth: 2.6)
                .rotationEffect(.degrees(-90))
            if let week = usage.week {
                if let elapsed = week.elapsed(at: now) {
                    Capsule().fill(Theme.text)
                        .frame(width: 1.8, height: 5)
                        .offset(y: -13.5)
                        .rotationEffect(.degrees(elapsed * 360))
                }
                Text(percent(week)).font(.system(size: 8.5, weight: .medium))
            }
        }
        .frame(width: 27, height: 27)
        .padding(2)
        .accessibilityLabel("Week \(usage.week.map(percent) ?? "no limit")")
    }

    private func bar(_ limit: AgentUsage.Limit) -> some View {
        GeometryReader { space in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.track).frame(height: 3)
                Capsule().fill(color).frame(width: space.size.width * limit.used, height: 3)
                if let elapsed = limit.elapsed(at: now) {
                    Capsule().fill(Theme.text)
                        .frame(width: 2, height: 9)
                        .offset(x: (space.size.width - 2) * elapsed)
                }
            }
        }
        .frame(height: 9)
        .accessibilityHidden(true)
    }

    private func percent(_ limit: AgentUsage.Limit) -> String {
        "\(Int((limit.used * 100).rounded()))%"
    }

    private func resets(_ words: String, _ limit: AgentUsage.Limit?) -> String? {
        limit.map { limit in
            guard let resetsAt = limit.resetsAt else { return "" }
            return "\(words) in \(shortDuration(resetsAt.timeIntervalSince(now)))"
        }
    }
}
