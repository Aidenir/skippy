import Foundation
import SkipperProtocol

/// What an agent did when it gave work to a task, instead of doing it itself.
public struct HandedOut: Sendable, Equatable {
    public enum Kind: Sendable { case created, passedOn }

    public let kind: Kind
    public let taskId: TaskId
    /// What was passed on.
    public let text: String?
}

extension ToolCall {
    /// Nil for every other tool, and for a call that is not done or did not work.
    public var handedOut: HandedOut? {
        guard status == .succeeded else { return nil }
        // Claude Code and Codex each have their own way to write a server's tool.
        switch name {
        case "mcp__skipper__create_task", "skipper/create_task":
            let start = "Created task "
            for case .text(let block) in content where block.text.hasPrefix(start) {
                let id = block.text.dropFirst(start.count).prefix { $0 != "." && !$0.isWhitespace }
                if !id.isEmpty { return HandedOut(kind: .created, taskId: String(id), text: nil) }
            }
            return nil
        case "mcp__skipper__message_task", "skipper/message_task":
            struct Input: Decodable {
                let task: String
                let text: String?
            }
            guard let json = inputJson,
                let input = try? JSONDecoder().decode(Input.self, from: Data(json.utf8))
            else { return nil }
            return HandedOut(kind: .passedOn, taskId: input.task, text: input.text)
        default: return nil
        }
    }
}

extension UserMessage {
    /// What the project's agent passed on to a task, without the line that says so.
    public var passedOnText: String? {
        let start = "From the project's chat:"
        guard sender == .skipper, text.hasPrefix(start) else { return nil }
        return text.dropFirst(start.count).trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

private let recently: TimeInterval = 24 * 60 * 60

extension Overview {
    /// The tasks to list below a project in the sidebar, in the order they were made. A project
    /// that is not open only shows what is going on or needs the user.
    public func sidebarTasks(in projectId: ProjectId, isOpen: Bool, now: Date) -> [ProjectTask] {
        let all = tasks(in: projectId)
        let groups = Dictionary(grouping: all, by: group(of:))
        var candidates = (groups[.needsYou] ?? []) + (groups[.working] ?? [])
        if isOpen {
            candidates += (groups[.waiting] ?? []) + (groups[.notStarted] ?? [])
            candidates += (groups[.done] ?? [])
                .filter { now.timeIntervalSince($0.updatedAt.date) < recently }
                .sorted { $0.updatedAt > $1.updatedAt }
        }
        // When there are too many, those that matter most to the user stay.
        let shown = Set(candidates.prefix(isOpen ? 8 : 4).map(\.id))
        return all.filter { shown.contains($0.id) }
    }
}
