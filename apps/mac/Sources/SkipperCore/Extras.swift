import Foundation
import SkipperProtocol

/// Tasks and plan limits, which the protocol does not have yet.
///
/// The app shows them when they are there. A real server leaves them empty for now.
public struct Extras: Sendable, Equatable {
    public var tasks: [ChatId: [TaskSummary]] = [:]
    public var usage: [AgentUsage] = []

    public init(tasks: [ChatId: [TaskSummary]] = [:], usage: [AgentUsage] = []) {
        self.tasks = tasks
        self.usage = usage
    }
}

public struct TaskSummary: Sendable, Equatable, Identifiable {
    public enum State: Sendable, Equatable {
        case waiting, working, fixing, needsYou, readyToMerge, merged
    }

    public let id: String
    public let title: String
    public let state: State
    public let agentId: AgentId?
    /// Such as "#12, ready to merge".
    public let detail: String

    public init(id: String, title: String, state: State, agentId: AgentId?, detail: String) {
        self.id = id
        self.title = title
        self.state = state
        self.agentId = agentId
        self.detail = detail
    }
}

/// How much of a subscription an agent has used.
public struct AgentUsage: Sendable, Equatable, Identifiable {
    public struct Limit: Sendable, Equatable {
        /// From 0 to 1.
        public let used: Double
        public let resetsAt: Date
        public let period: TimeInterval

        public init(used: Double, resetsAt: Date, period: TimeInterval) {
            self.used = min(max(used, 0), 1)
            self.resetsAt = resetsAt
            self.period = period
        }

        /// How much of the period has passed, from 0 to 1.
        public func elapsed(at now: Date) -> Double {
            guard period > 0 else { return 0 }
            return min(max(1 - resetsAt.timeIntervalSince(now) / period, 0), 1)
        }
    }

    public let agentId: AgentId
    public let name: String
    public let week: Limit?
    public let session: Limit?

    public var id: AgentId { agentId }

    public init(agentId: AgentId, name: String, week: Limit?, session: Limit?) {
        self.agentId = agentId
        self.name = name
        self.week = week
        self.session = session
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
