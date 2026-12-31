import Foundation
import SkipperProtocol

/// How much of a subscription an agent has used, as the sidebar shows it.
public struct AgentUsage: Sendable, Equatable, Identifiable {
    public struct Limit: Sendable, Equatable {
        /// From 0 to 1.
        public let used: Double
        public let resetsAt: Date?
        public let period: TimeInterval?

        public init(used: Double, resetsAt: Date?, period: TimeInterval?) {
            self.used = min(max(used, 0), 1)
            self.resetsAt = resetsAt
            self.period = period
        }

        /// How much of the period has passed, from 0 to 1.
        public func elapsed(at now: Date) -> Double? {
            guard let resetsAt, let period, period > 0 else { return nil }
            return min(max(1 - resetsAt.timeIntervalSince(now) / period, 0), 1)
        }
    }

    public let agentId: AgentId
    public let name: String
    public let week: Limit?
    public let session: Limit?
    /// The plan is used up, and the agent now costs extra.
    public let usesPaidExtra: Bool
    /// The plan is used up, and nothing starts by itself until this ends.
    public let pause: PausedWork?

    public var id: AgentId { agentId }

    public init(_ plan: PlanLimits, name: String) {
        agentId = plan.agentId
        self.name = name
        week = Self.limit(.weekly, of: plan)
        session = Self.limit(.session, of: plan)
        usesPaidExtra = plan.usesPaidExtra
        if case .paused(let work) = plan.automaticWork { pause = work } else { pause = nil }
    }

    /// Limits for one model alone are left out, because the meter has no room to explain them.
    private static func limit(_ kind: PlanLimitKind, of plan: PlanLimits) -> Limit? {
        plan.limits.first { $0.kind == kind && $0.scope == nil }.map {
            Limit(
                used: $0.usedPercent / 100, resetsAt: $0.resetsAt?.date,
                period: $0.periodMinutes.map { TimeInterval($0) * 60 })
        }
    }
}

/// Such as "2d 1h", "1h 24m" or "5m".
public func shortDuration(_ seconds: TimeInterval) -> String {
    let minutes = Int(max(0, seconds) / 60)
    let (days, hours) = (minutes / 1440, minutes / 60 % 24)
    if days > 0 { return "\(days)d \(hours)h" }
    if hours > 0 { return "\(hours)h \(minutes % 60)m" }
    return "\(minutes)m"
}
