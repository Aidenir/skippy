import Foundation
import SkipperProtocol

/// What the server leaves to the user.
extension FakeServer {
    @discardableResult
    func decide(
        _ kind: DecisionKind, _ text: String, details: String? = nil, options: [QuestionOption],
        projectId: ProjectId? = nil
    ) -> DecisionId {
        let decision = Decision(
            id: UUID().uuidString, kind: kind, text: text, details: details, quote: nil,
            quotes: nil, options: options, projectId: projectId, taskId: nil,
            pullRequestId: nil, createdAt: now, state: .open)
        set(decision)
        return decision.id
    }

    /// The plan with an agent is used up.
    func pause(_ agentId: AgentId, until: Timestamp?) {
        setAutomaticWork(.paused(PausedWork(since: now, until: until)), of: agentId)
        decide(
            .planLimit, "The plan is used up. Should agents go on?",
            options: [
                QuestionOption(id: "wait", label: "Wait", description: nil),
                QuestionOption(id: "goOn", label: "Go on", description: "That can cost extra"),
            ])
    }

    func answer(_ answer: AnswerDecision) -> CommandOutcome {
        guard let decision = decisions[answer.decisionId], decision.state == .open,
            decision.options.contains(where: { $0.id == answer.optionId })
        else {
            return .failed(
                Failure(reason: .wrongState, message: "This was already decided."))
        }
        set(decision.with(state: .answered(DecisionAnswer(optionId: answer.optionId))))
        return .done
    }

    func goOn(_ choice: ContinueAutomaticWork) -> CommandOutcome {
        setAutomaticWork(.continued(ContinuedWork(until: nil)), of: choice.agentId)
        for decision in decisions.values where decision.kind == .planLimit && decision.state == .open {
            set(decision.with(state: .withdrawn))
        }
        return .done
    }

    private func set(_ decision: Decision) {
        decisions[decision.id] = decision
        publish(.decision(decision))
    }

    private func setAutomaticWork(_ work: AutomaticWork, of agentId: AgentId) {
        guard let index = planLimits.firstIndex(where: { $0.agentId == agentId }) else { return }
        let old = planLimits[index]
        planLimits[index] = PlanLimits(
            agentId: agentId, limits: old.limits, usesPaidExtra: old.usesPaidExtra,
            automaticWork: work, readAt: now)
        publish(.planLimits(planLimits[index]))
    }
}

extension Decision {
    fileprivate func with(state: DecisionState) -> Decision {
        Decision(
            id: id, kind: kind, text: text, details: details, quote: quote,
            quotes: quotes, options: options, projectId: projectId, taskId: taskId,
            pullRequestId: pullRequestId, createdAt: createdAt, state: state)
    }
}
