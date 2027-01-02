import SkipperCore
import SkipperProtocol
import SwiftUI

/// The chat's agent, and a way to hand the chat to another one.
struct AgentMenu: View {
    let session: ServerSession
    let chat: Chat
    @Environment(AppModel.self) private var model

    var body: some View {
        Circle().fill(Theme.agent(chat.agentId)).frame(width: 7, height: 7)
        if others.isEmpty {
            Text(name).foregroundStyle(Theme.muted)
        } else {
            Menu(name) {
                ForEach(others, id: \.id) { agent in
                    if session.overview.runningTurn(in: chat.id) == nil {
                        Button("Switch to \(agent.name)") { change(to: agent.id) }
                    } else {
                        Section("Switch to \(agent.name)") {
                            Button("When \(name) is done") { change(to: agent.id) }
                            Button("Now, and stop \(name)") {
                                change(to: agent.id, interrupt: true)
                            }
                        }
                    }
                }
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .help("Hand this chat to another agent. It is told what happened so far.")
        }
        if let next = chat.nextAgentId, next != chat.agentId {
            HStack(spacing: 4) {
                Text("then \(session.name(ofAgent: next))").foregroundStyle(Theme.agent(next))
                Button("Stay with \(name)", systemImage: "xmark.circle.fill") {
                    change(to: chat.agentId)
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.plain)
                .foregroundStyle(Theme.muted)
                .help("Stay with \(name)")
            }
        }
    }

    private var name: String { session.name(ofAgent: chat.agentId) }
    private var others: [Agent] { session.agents.filter { $0.id != chat.agentId } }

    private func change(to agentId: AgentId, interrupt: Bool = false) {
        model.perform(
            .switchAgent(SwitchAgent(chatId: chat.id, agentId: agentId, interrupt: interrupt)))
    }
}

/// The agent that new work starts with.
struct NewAgentMenu: View {
    let session: ServerSession
    let agentId: AgentId
    let choose: (AgentId) -> Void

    var body: some View {
        Circle().fill(Theme.agent(agentId)).frame(width: 7, height: 7)
        Menu(session.name(ofAgent: agentId)) {
            Picker("Agent", selection: Binding { agentId } set: { choose($0) }) {
                ForEach(session.agents, id: \.id) { Text($0.name).tag($0.id) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Agent")
    }
}

/// In the chat: where another agent took over, and what it was told.
struct AgentSwitchNotice: View {
    let change: AgentSwitch
    @Environment(AppModel.self) private var model

    var body: some View {
        if change.brief.isEmpty {
            Label(title, systemImage: symbol)
                .font(.system(size: 13)).foregroundStyle(Theme.muted)
        } else {
            Fold(title: title, symbol: symbol) { MarkdownView(text: change.brief) }
        }
    }

    private var symbol: String { "arrow.left.arrow.right" }

    private var title: String {
        "\(name(of: change.to)) took over from \(name(of: change.from))"
    }

    private func name(of id: AgentId) -> String { model.session?.name(ofAgent: id) ?? id }
}
