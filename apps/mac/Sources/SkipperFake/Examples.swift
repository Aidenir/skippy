import Foundation
import SkipperCore
import SkipperProtocol

/// The example server that the app can show without any setup.
public struct ExampleServer: Sendable {
    public let server: FakeServer
    public let saved: SavedServer
    public let extras: Extras

    public static func make() async throws -> ExampleServer {
        let server = FakeServer(name: "Example server", fingerprint: "example")
        let extras = await server.addExamples()
        let key = DeviceKey.makeSoftware()
        let deviceId = try await server.addDevice(key)
        let saved = SavedServer(
            name: server.name, address: "in this app", fingerprint: server.fingerprint,
            deviceId: deviceId, key: key)
        return ExampleServer(server: server, saved: saved, extras: extras)
    }

    public var connect: TransportFactory {
        { [server] _, fingerprint in LocalTransport(server: server, fingerprint: fingerprint) }
    }
}

extension FakeServer {
    /// Fills in made-up chats, and returns the tasks and limits that go with them.
    @discardableResult
    public func addExamples() -> Extras {
        let day: UInt64 = 24 * 60 * 60 * 1000
        let folder = "/work/shop"

        addChat(
            title: "Rename the image cache", agentId: "codex", folder: "/work/images",
            updatedAt: now - 40 * day)
        addChat(
            title: "Regex for postcodes", agentId: "claude", folder: folder,
            updatedAt: now - 3 * day)
        addChat(
            title: "Why is the build slow?", agentId: "claude", folder: folder,
            updatedAt: now - day)
        addQuestion(folder: folder, updatedAt: now - 7_200_000)
        addSearch(folder: "/work/search", updatedAt: now - 1_200_000)
        let main = addMain(folder: folder)

        return Extras(tasks: [main: Self.tasks], usage: Self.usage(at: Date()))
    }

    private func addQuestion(folder: String, updatedAt: Timestamp) {
        let chat = addChat(
            title: "Sort the wish list", agentId: "codex", folder: folder, updatedAt: updatedAt)
        let turn = startTurn(in: chat, by: .message)
        addItem(to: chat, turnId: turn.id, said("Let people sort their wish list."))
        addItem(
            to: chat, turnId: turn.id,
            wrote("The list has no saved order yet, so I need to know what comes first."))
        ask(
            .questions(
                Questions(questions: [
                    Question(
                        id: "order", text: "Which order should the wish list start in?",
                        options: [
                            QuestionOption(
                                id: "added", label: "Date added",
                                description: "Newest first, like today"),
                            QuestionOption(
                                id: "price", label: "Price", description: "Lowest first"),
                        ], allowsSeveral: false, allowsText: true)
                ])), in: turn)
    }

    private func addSearch(folder: String, updatedAt: Timestamp) {
        let chat = addChat(
            title: "Faster search", agentId: "claude", folder: folder, updatedAt: updatedAt)
        let turn = startTurn(in: chat, by: .message)
        addItem(to: chat, turnId: turn.id, said("Search takes two seconds. Find out why."))
        addItem(
            to: chat, turnId: turn.id,
            tool("Measure 50 searches", .execute, status: .running))
    }

    private func addMain(folder: String) -> ChatId {
        let chat = addChat(
            title: "Gift cards", agentId: "claude", folder: folder, updatedAt: now,
            context: ContextUsage(usedTokens: 58_000, sizeTokens: 200_000, cost: nil))
        let turn = startTurn(in: chat, by: .message)
        func add(_ content: ItemContent, under parent: Item? = nil) -> Item {
            addItem(to: chat, turnId: turn.id, parentId: parent?.id, content)
        }
        _ = add(said("Start on gift cards. Old orders have to keep working."))
        _ = add(tool("Read orders.ts", .read))
        _ = add(tool("Read checkout.ts", .read))
        _ = add(tool("Search for “voucher”", .search))
        _ = add(
            wrote(
                """
                I split the work into five tasks. Three can run now, and the email waits until \
                the balance is merged.

                - **Balance** comes first, because everything else reads it.
                - Old orders keep their `total`, so nothing has to be migrated.
                """))
        _ = add(
            .plan(
                Plan(entries: [
                    PlanEntry(text: "Split the work", priority: .high, status: .completed),
                    PlanEntry(text: "Review the balance", priority: .high, status: .inProgress),
                    PlanEntry(text: "Merge it, then start on the email", priority: .medium, status: .pending),
                ])))
        _ = add(said("Is there a ticket about refunds already?"))
        let search = add(.subagent(Subagent(title: "Look for refund tickets", status: .succeeded)))
        _ = add(tool("Search the tickets for “refund”", .search), under: search)
        _ = add(wrote("One open ticket matches."), under: search)
        _ = add(
            wrote("Yes, one, and nobody has it. I added it to the tasks without starting it."))
        _ = add(
            .shell(
                BackgroundShell(
                    command: "npm run dev", status: .running,
                    output: "Ready on http://localhost:3000\n", exitCode: nil)))
        ask(
            .permission(
                Permission(
                    title: "npm install qrcode && npm run build && npm test -- --run src/gift-cards",
                    options: [
                        PermissionOption(id: "yes", label: "Allow", kind: .allowOnce, lasting: nil),
                        PermissionOption(
                            id: "always",
                            label: "Always allow in this chat: commands that start with npm install, "
                                + "commands that start with npm run build, and commands that start "
                                + "with npm test, in the folder of this chat",
                            kind: .allowAlways, lasting: nil),
                        PermissionOption(id: "no", label: "Don’t allow", kind: .rejectOnce, lasting: nil),
                    ])), in: turn)
        return chat
    }

    private static let tasks = [
        TaskSummary(
            id: "1", title: "Keep a balance per card", state: .readyToMerge, agentId: "codex",
            detail: "#31, ready to merge"),
        TaskSummary(
            id: "2", title: "Pay with a gift card", state: .fixing, agentId: "claude",
            detail: "#32, fixing 1 check"),
        TaskSummary(
            id: "3", title: "Show the balance in the account", state: .working,
            agentId: "claude", detail: "writing tests"),
        TaskSummary(
            id: "4", title: "Email the card to the recipient", state: .waiting, agentId: nil,
            detail: "Starts after #31"),
        TaskSummary(
            id: "5", title: "Describe gift cards in the help", state: .merged, agentId: "codex",
            detail: "#30, merged"),
    ]

    private static func usage(at now: Date) -> [AgentUsage] {
        let hour: TimeInterval = 3600
        return [
            AgentUsage(
                agentId: "claude", name: "Claude",
                week: .init(used: 0.68, resetsAt: now + 49.5 * hour, period: 168 * hour),
                session: .init(used: 0.42, resetsAt: now + 1.41 * hour, period: 5 * hour)),
            AgentUsage(
                agentId: "codex", name: "Codex",
                week: .init(used: 0.31, resetsAt: now + 110.5 * hour, period: 168 * hour),
                session: nil),
        ]
    }

    /// Pairs a device without the connection steps.
    func addDevice(_ key: DeviceKey) throws -> DeviceId {
        try addDevice(publicKey: key.publicKey(), name: "This Mac")
    }
}

private func said(_ text: String) -> ItemContent {
    .userMessage(UserMessage(text: text, attachments: [], sender: .user, delivery: .delivered))
}

private func wrote(_ text: String) -> ItemContent {
    .agentMessage(AgentText(text: text, attachments: [], complete: true))
}

private func tool(
    _ title: String, _ kind: ToolKind, status: ToolStatus = .succeeded
) -> ItemContent {
    .toolCall(
        ToolCall(
            name: nil, title: title, kind: kind, status: status, content: [], locations: [],
            inputJson: nil, outputJson: nil))
}
