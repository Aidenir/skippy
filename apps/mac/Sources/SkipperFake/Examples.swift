import Foundation
import SkipperCore
import SkipperProtocol

/// The example server that the app can show without any setup.
public struct ExampleServer: Sendable {
    public let server: FakeServer
    public let saved: SavedServer

    public static func make(pace: Duration = .milliseconds(60)) async throws -> ExampleServer {
        let server = FakeServer(name: "Example server", fingerprint: "example", pace: pace)
        await server.addExamples()
        let key = DeviceKey.makeSoftware()
        let deviceId = try await server.addDevice(key)
        let saved = SavedServer(
            name: server.name, address: "in this app", fingerprint: server.fingerprint,
            deviceId: deviceId, key: key)
        return ExampleServer(server: server, saved: saved)
    }

    public var connect: TransportFactory {
        { [server] _, fingerprint in LocalTransport(server: server, fingerprint: fingerprint) }
    }
}

extension FakeServer {
    /// Fills in made-up projects, chats and limits.
    public func addExamples() {
        let day: UInt64 = 24 * 60 * 60 * 1000
        let folder = "/work/shop"

        addChat(
            title: "Rename the image cache", agentId: "opencode", folder: "/work/images",
            updatedAt: now - 40 * day)
        addLinear()
        addOtherProjects(day: day)
        addChat(
            title: "Regex for postcodes", agentId: "claude", folder: folder,
            updatedAt: now - 3 * day)
        addChat(
            title: "Why is the build slow?", agentId: "claude", folder: folder,
            updatedAt: now - day)
        addQuestion(folder: folder, updatedAt: now - 7_200_000)
        addSearch(folder: "/work/search", updatedAt: now - 1_200_000)
        addMain(folder: folder)
        planLimits = Self.limits(at: now)
        settings = ServerSettings(
            startFolder: "/work", startFolders: ["/work", "/work/search"], defaultAgentId: nil,
            agentDefaults: [])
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

    /// Tickets that a project can start from.
    private func addLinear() {
        set(Service(id: .linear, state: .connected, account: "you@example.com"))
        set(Service(id: .gitHub, state: .connected, account: "you"))
        func ticket(
            _ number: Int, _ title: String, _ state: String, _ kind: TicketStateKind,
            under parent: Int? = nil, assignee: String? = "You"
        ) {
            linear.append(
                Ticket(
                    id: "ticket-\(number)", key: "SHOP-\(number)", title: title,
                    url: "https://linear.app/example/issue/SHOP-\(number)",
                    state: TicketState(name: state, kind: kind),
                    parentId: parent.map { "ticket-\($0)" }, assignee: assignee,
                    isMine: assignee == "You", archived: false, updatedAt: now))
        }
        ticket(40, "Sell gift cards", "In Progress", .started)
        ticket(41, "Keep a balance per card", "In Review", .started, under: 40)
        ticket(42, "Pay with a gift card", "In Review", .started, under: 40)
        ticket(43, "Show the balance in the account", "In Progress", .started, under: 40)
        ticket(44, "Email the card to the recipient", "Todo", .unstarted, under: 40)
        ticket(52, "Refunds back to a gift card", "Backlog", .backlog, assignee: nil)
        ticket(60, "Let people follow a product", "Todo", .unstarted)
        ticket(61, "Follow button on the product page", "Todo", .unstarted, under: 60)
        ticket(62, "Email when it is back in stock", "Todo", .unstarted, under: 60)
    }

    private func addOtherProjects(day: UInt64) {
        let docs = repository(at: "/work/docs")
        let sizes = addProject(
            title: "Size guide", agentId: "claude", repositoryIds: [docs], updatedAt: now - day)
        addTask("Collect the sizes of every brand", in: sizes)
        decide(
            .relatedTicket, "Start on SHOP-61 as well?",
            details: "It asks for the same sizes in the help, so one change could cover both.",
            options: [
                QuestionOption(id: "yes", label: "Start it", description: nil),
                QuestionOption(id: "no", label: "Leave it", description: nil),
            ], projectId: sizes)
        addProject(
            title: "Dependency updates", agentId: "codex",
            repositoryIds: [repository(at: "/work/shop", trust: .trusted)],
            updatedAt: now - 2 * day)
    }

    private func addTasks(to projectId: ProjectId) {
        func start(_ taskId: TaskId, with agentId: AgentId, isWorking: Bool = false) {
            guard let task = tasks[taskId] else { return }
            let chat = addChat(
                title: task.title, agentId: agentId, folder: "/work/tasks/\(taskId)",
                projectId: projectId, taskId: taskId, updatedAt: now - 600_000)
            let turn = startTurn(in: chat, by: .message)
            addItem(to: chat, turnId: turn.id, said(task.title))
            if isWorking {
                addItem(
                    to: chat, turnId: turn.id, tool("Run the tests", .execute, status: .running))
                addWebPage(at: 5173, in: chat)
            } else {
                addItem(to: chat, turnId: turn.id, wrote("Done, and the pull request is open."))
                end(turn, .finished)
                setStatus(.idle, of: chat)
            }
        }
        func open(
            _ number: UInt32, for taskId: TaskId, checks: [CheckStatus],
            blockers: [MergeBlocker] = [], state: PullRequestState = .open,
            fix: AutomaticFix? = nil
        ) {
            guard let task = tasks[taskId],
                let shop = repositories[repository(at: "/work/shop")]
            else { return }
            let names = ["Tests", "Types", "Browser tests"]
            addPullRequest(
                number: number, for: task, in: shop,
                checks: zip(names, checks).map {
                    Check(name: $0, status: $1, url: nil, required: true)
                }, blockers: blockers, state: state, fix: fix)
        }
        let balance = addTask("Keep a balance per card", in: projectId, ticketId: "ticket-41")
        start(balance, with: "codex")
        open(31, for: balance, checks: [.passed, .passed, .passed])

        let pay = addTask("Pay with a gift card", in: projectId, ticketId: "ticket-42")
        start(pay, with: "claude")
        open(
            32, for: pay, checks: [.passed, .passed, .failed],
            blockers: [.checksFailed, .reviewNeeded],
            fix: AutomaticFix(
                state: .working, problems: [.check(FailedCheck(name: "Tests", url: nil))],
                attempt: 1, maxAttempts: 3, chatId: nil))

        let show = addTask(
            "Show the balance in the account", in: projectId, ticketId: "ticket-43",
            progress: "writing tests")
        start(show, with: "claude", isWorking: true)

        addTask("Email the card to the recipient", in: projectId, ticketId: "ticket-44")

        let help = addTask("Describe gift cards in the help", in: projectId)
        start(help, with: "codex")
        open(30, for: help, checks: [.passed], state: .merged)
    }

    private func addMain(folder: String) {
        for ticket in linear.prefix(5) { set(ticket) }
        let project = addProject(
            title: "Gift cards", agentId: "claude",
            repositoryIds: [
                repository(at: folder, trust: .trusted),
                repository(at: "/work/emails", trust: .trusted),
            ], ticketId: "ticket-40", pinned: true,
            context: ContextUsage(usedTokens: 58_000, sizeTokens: 200_000, cost: nil))
        addTasks(to: project)
        guard let chat = projects[project]?.chatId else { return }
        let turn = startTurn(in: chat, by: .message)
        func add(_ content: ItemContent, under parent: Item? = nil) -> Item {
            addItem(to: chat, turnId: turn.id, parentId: parent?.id, content)
        }
        _ = add(said("Start on gift cards. Old orders have to keep working."))
        _ = add(tool("Read orders.ts", .read))
        _ = add(tool("Read checkout.ts", .read))
        _ = add(tool("Search for “voucher”", .search))
        let made = tasks.values.filter { $0.projectId == project && $0.status != .done }
            .sorted { $0.createdAt < $1.createdAt }
        for task in made.prefix(3) {
            _ = add(
                .toolCall(
                    ToolCall(
                        name: "mcp__skipper__create_task", title: "create_task (skipper)",
                        kind: .other, status: .succeeded,
                        content: [.text(TextBlock(text: "Created task \(task.id)."))],
                        locations: [], inputJson: nil, outputJson: nil)))
        }
        _ = add(
            wrote(
                """
                I split the work into five tasks. Three can run now, and the email waits until \
                the balance is merged.

                - **Balance** comes first, because everything else reads `src/gift-cards/balance.ts`.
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
        addWebPage(at: 3000, in: chat)
        let words = add(said("You can merge everything in this trip."))
        let answer = give(
            .merge, .project(project), allowed: true,
            words: UsersWords(
                chatId: chat, itemId: words.id, text: "You can merge everything in this trip."))
        _ = add(.standingAnswer(StandingAnswerNote(answer: answer, removed: false)))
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
    }

    private static func limits(at now: Timestamp) -> [PlanLimits] {
        func limit(
            _ kind: PlanLimitKind, _ used: Double, resetsInHours hours: Double, of period: UInt32
        ) -> PlanLimit {
            PlanLimit(
                kind: kind, scope: nil, usedPercent: used,
                resetsAt: now + Timestamp(hours * 3_600_000), periodMinutes: period * 60)
        }
        return [
            PlanLimits(
                agentId: "claude",
                limits: [
                    limit(.session, 42, resetsInHours: 1.41, of: 5),
                    limit(.weekly, 68, resetsInHours: 49.5, of: 168),
                ], usesPaidExtra: false, automaticWork: .allowed, readAt: now),
            PlanLimits(
                agentId: "codex", limits: [limit(.weekly, 31, resetsInHours: 110.5, of: 168)],
                usesPaidExtra: false, automaticWork: .allowed, readAt: now),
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
