package skipper.app

import kotlinx.coroutines.channels.Channel
import skipper.core.DeviceKey
import skipper.core.Incoming
import skipper.core.SavedServer
import skipper.core.Transport
import skipper.protocol.*

/** A made-up server with a project in full swing. It answers like the real one, from memory. */
class Example {
    val commands = mutableListOf<Command>()
    private val now = System.currentTimeMillis().toULong()
    private val hour = 3_600_000uL
    private val items = mutableMapOf<ChatId, MutableList<Item>>()
    private val turns = mutableListOf<Turn>()
    private val requests = mutableListOf<Request>()
    private var positions = 0uL
    private var connection: Connection? = null
    private var seq = 1uL

    private val shop = GitHubRepository("github.com", "example/shop")
    private val abilities = AgentAbilities(
        interrupt = true, steer = false, resume = true, attachments = true, editWaiting = true, planFirst = true)
    private val agents = listOf(Agent("claude", "Claude", abilities), Agent("codex", "Codex", abilities))

    val saved = SavedServer("home", "Home server", "home:7420", "f".repeat(64), "phone", "key")

    fun connect(@Suppress("unused") address: String, fingerprint: String): Transport =
        Connection(fingerprint).also { connection = it }

    private val snapshot by lazy { makeSnapshot() }

    private inner class Connection(private val fingerprint: String) : Transport {
        private val answers = Channel<Incoming>(Channel.UNLIMITED)

        fun answer(message: ServerMessage) {
            answers.trySend(Incoming.Text(protocolJson.encodeToString(ServerMessage.serializer(), message)))
        }

        override suspend fun open(): String {
            answer(ServerMessage.Hello(Hello(PROTOCOL_VERSION, PROTOCOL_VERSION, "challenge")))
            return fingerprint
        }

        override fun send(text: String) {
            when (val message = protocolJson.decodeFromString(ClientMessage.serializer(), text)) {
                is ClientMessage.Pair -> answer(ServerMessage.Paired(Paired("phone")))
                is ClientMessage.SignIn -> answer(ServerMessage.Welcome(Welcome("Home server", "0.2.0", "log", agents)))
                is ClientMessage.Subscribe -> {
                    answer(ServerMessage.Snapshot(snapshot))
                    answer(ServerMessage.CaughtUp)
                }
                is ClientMessage.Query -> answer(ServerMessage.QueryResult(QueryResult(message.data.id, ask(message.data.query))))
                is ClientMessage.Command -> {
                    commands += message.data.command
                    answer(ServerMessage.CommandResult(CommandResult(message.data.id, perform(message.data.command))))
                }
                else -> error("The app sent $message")
            }
        }

        override fun send(bytes: ByteArray) = error("The app sent bytes")
        override suspend fun receive() = answers.receive()
        override fun close() = Unit
    }

    fun change(change: Change) {
        connection?.answer(ServerMessage.Event(Event(++seq, now, change)))
    }

    private fun perform(command: Command): CommandOutcome {
        when (command) {
            is Command.AnswerRequest -> requests.first { it.id == command.data.requestId }
                .let { change(Change.Request(it.copy(state = RequestState.Answered(command.data.answer)))) }
            is Command.CreateProject -> return CommandOutcome.ProjectCreated(ProjectCreated("gift", "gift-chat"))
            is Command.SendMessage -> {
                val chatId = command.data.chatId
                val item = item(chatId, said(command.data.text))
                change(Change.Item(item))
                return CommandOutcome.MessageSaved(MessageSaved(item.id))
            }
            is Command.SaveFile -> return CommandOutcome.FileSaved(FileSaved("2"))
            else -> Unit
        }
        return CommandOutcome.Done
    }

    private fun ask(query: Query): QueryOutcome = when (query) {
        is Query.ChatItems -> query.data.chatId.let { chatId ->
            QueryOutcome.ChatItems(
                ChatItems(
                    chatId, items[chatId].orEmpty(), turns.filter { it.chatId == chatId },
                    requests.filter { it.chatId == chatId }, false))
        }
        is Query.AgentOptions -> QueryOutcome.AgentOptions(
            AgentOptions(
                listOf(
                    Model("large", "Large", "For the hardest work", listOf("low", "medium", "high"), "high", true, true),
                    Model("small", "Small", "Quick and cheap", listOf("low", "high"), "low", false)),
                listOf(
                    AgentCommand("review", "Looks for mistakes in the changes", "[file]"),
                    AgentCommand("compact", "Makes room in the memory"))))
        is Query.ChangedFiles -> QueryOutcome.ChangedFiles(
            ChangedFiles(
                listOf(
                    ChangedFile("src/gift-cards/balance.ts", null, FileChangeKind.Added, 24u, 0u, false),
                    ChangedFile("src/orders/total.ts", null, FileChangeKind.Modified, 6u, 3u, false)),
                false))
        is Query.FileChange -> QueryOutcome.FileChange(
            FileChange(
                ChangedFile(query.data.path, null, FileChangeKind.Modified, 2u, 1u, false),
                FileChangeContent.Text(
                    TextChange(
                        listOf(
                            Hunk(
                                12u, 12u, "total", listOf(
                                    ChangedLine(LineKind.Unchanged, "export function total(order: Order) {"),
                                    ChangedLine(LineKind.Removed, "  return sum(order.lines)"),
                                    ChangedLine(LineKind.Added, "  const paid = balance(order.card)"),
                                    ChangedLine(LineKind.Added, "  return Math.max(0, sum(order.lines) - paid)"),
                                    ChangedLine(LineKind.Unchanged, "}"))))))))
        is Query.FindTickets -> QueryOutcome.Tickets(Tickets(tickets.filter { it.state.kind == TicketStateKind.Unstarted }))
        is Query.FindFolders ->
            QueryOutcome.Folders(Folders(listOf(Folder("/work/shop", true), Folder("/work/emails", true))))
        is Query.ListFolder -> QueryOutcome.Folder(
            FolderContents(
                if (query.data.path.isEmpty()) listOf(FolderEntry("src", true), FolderEntry("README.md", false))
                else listOf(FolderEntry("total.ts", false)), false))
        is Query.ReadFile -> QueryOutcome.File(
            FileContent.Text(TextFile("export function total(order: Order) {\n  return sum(order.lines)\n}\n", "1")))
        is Query.FindFiles -> QueryOutcome.Files(
            FoundFiles(listOf(FoundFile("src/orders", true), FoundFile("src/orders/total.ts", false))))
        else -> QueryOutcome.Failed(Failure(FailureReason.Unsupported, "Not in the example"))
    }

    // What is on it

    private val tickets = listOf(
        ticket(40, "Sell gift cards", TicketStateKind.Started), ticket(41, "Keep a balance per card", TicketStateKind.Started),
        ticket(44, "Email the card to the recipient", TicketStateKind.Unstarted),
        ticket(60, "Let people follow a product", TicketStateKind.Unstarted))

    private fun ticket(number: Int, title: String, kind: TicketStateKind) = Ticket(
        "ticket-$number", "SHOP-$number", title, "https://linear.app/example/issue/SHOP-$number",
        TicketState(if (kind == TicketStateKind.Started) "In Progress" else "Todo", kind), isMine = true,
        archived = false, updatedAt = now)

    private fun said(text: String) =
        ItemContent.UserMessage(UserMessage(text, emptyList(), Sender.User, Delivery.Delivered))

    private fun wrote(text: String) = ItemContent.AgentMessage(AgentText(text, emptyList(), true))

    private fun tool(title: String, kind: ToolKind, status: ToolStatus = ToolStatus.Succeeded) = ItemContent.ToolCall(
        ToolCall(title = title, kind = kind, status = status, content = emptyList(), locations = emptyList()))

    private fun item(chatId: ChatId, content: ItemContent, parent: Item? = null): Item {
        val position = ++positions
        return Item("item-$position", chatId, "turn-$chatId", parent?.id, position, now - hour + position * 1000uL, content)
            .also { items.getOrPut(chatId) { mutableListOf() } += it }
    }

    private fun chat(
        id: String, title: String, agent: AgentId, status: ChatStatus, project: String? = null, task: String? = null,
        context: ContextUsage? = null,
    ): Chat {
        val isOver = status == ChatStatus.Idle
        turns += Turn(
            "turn-$id", id, agent, TurnStart.Message, now - hour,
            if (isOver) TurnEnd(TurnEndReason.Finished, now) else null)
        return Chat(
            id, project, task, title, agent, settings = ChatSettings(planFirst = false), folder = "/work/shop",
            status = status, archived = false, context = context, createdAt = now - hour, updatedAt = now - hour / 2uL)
    }

    private fun ask(chatId: ChatId, content: RequestContent) {
        requests += Request("request-$chatId", chatId, "turn-$chatId", createdAt = now, content = content, state = RequestState.Open)
    }

    private fun task(id: String, title: String, status: TaskStatus, progress: String? = null, ticket: String? = null) =
        ProjectTask(
            id, "gift", null, title, "People should get this by email.", ticket, status, progress,
            createdAt = now - hour + id.last().code.toULong(), updatedAt = now)

    private fun pullRequest(
        number: Int, task: ProjectTask, failed: Boolean, state: PullRequestState = PullRequestState.Open,
        fix: AutomaticFix? = null,
    ) = PullRequest(
        "pr-$number", "gift", task.id, shop, number.toUInt(), "https://github.com/example/shop/pull/$number",
        PullRequestDetails(
            task.title, state, false, null, "branch-$number", "main", "abc",
            listOf("Tests", "Types", "Browser tests").mapIndexed { index, name ->
                Check(name, if (failed && index == 2) CheckStatus.Failed else CheckStatus.Passed, required = true)
            },
            emptyList(), if (failed) listOf(MergeBlocker.ChecksFailed, MergeBlocker.ReviewNeeded) else emptyList(),
            listOf(MergeMethod.Squash), MergeMethod.Squash),
        fix = fix, updatedAt = now)

    private fun limit(kind: PlanLimitKind, used: Double, hours: Double, period: UInt) =
        PlanLimit(kind, null, used, now + (hours * 3_600_000).toLong().toULong(), period * 60u)

    private fun makeSnapshot(): Snapshot {
        val tasks = listOf(
            task("task-1", "Keep a balance per card", TaskStatus.ReadyToMerge, ticket = "ticket-41"),
            task("task-2", "Pay with a gift card", TaskStatus.InReview),
            task("task-3", "Show the balance in the account", TaskStatus.Working, "writing tests"),
            task("task-4", "Email the card to the recipient", TaskStatus.NotStarted, ticket = "ticket-44"),
            task("task-5", "Describe gift cards in the help", TaskStatus.Done))
        val chats = listOf(
            chat(
                "gift-chat", "Gift cards", "claude", ChatStatus.NeedsYou, "gift",
                context = ContextUsage(58_000u, 200_000u)),
            chat("task-1-chat", tasks[0].title, "codex", ChatStatus.Idle, "gift", "task-1"),
            chat("task-2-chat", tasks[1].title, "claude", ChatStatus.Idle, "gift", "task-2"),
            chat("task-3-chat", tasks[2].title, "claude", ChatStatus.Working, "gift", "task-3"),
            chat("sizes-chat", "Size guide", "claude", ChatStatus.Idle, "sizes"),
            chat("wish", "Sort the wish list", "codex", ChatStatus.NeedsYou),
            chat("search", "Faster search", "claude", ChatStatus.Working),
            chat("build", "Why is the build slow?", "claude", ChatStatus.Idle))

        item("gift-chat", said("Start on gift cards. Old orders have to keep working."))
        item("gift-chat", tool("Read orders.ts", ToolKind.Read))
        item("gift-chat", tool("Read checkout.ts", ToolKind.Read))
        item("gift-chat", tool("Search for “voucher”", ToolKind.Search))
        item(
            "gift-chat", wrote(
                "I split the work into five tasks. Three can run now, and the email waits until the balance is merged.\n\n" +
                    "- **Balance** comes first, because everything else reads `balance.ts`.\n" +
                    "- Old orders keep their `total`, so nothing has to be migrated."))
        item("gift-chat", said("Is there a ticket about refunds already?"))
        val search = item("gift-chat", ItemContent.Subagent(Subagent("Look for refund tickets", WorkStatus.Succeeded)))
        item("gift-chat", wrote("One open ticket matches."), search)
        item("gift-chat", wrote("Yes, one, and nobody has it. I added it to the tasks without starting it."))
        val dev = item(
            "gift-chat", ItemContent.Shell(BackgroundShell("npm run dev", WorkStatus.Running, "Ready on port 3000\n")))
        ask(
            "gift-chat", RequestContent.Permission(
                Permission(
                    "npm install qrcode", listOf(
                        PermissionOption("yes", "Allow", PermissionKind.AllowOnce),
                        PermissionOption("no", "Don’t allow", PermissionKind.RejectOnce)))))
        item("task-1-chat", said("Keep a balance per card"))
        item("task-1-chat", tool("Edit balance.ts", ToolKind.Edit))
        item("task-1-chat", wrote("Each card now has its own balance, and old orders keep their total."))
        item("wish", said("Let people sort their wish list."))
        ask(
            "wish", RequestContent.Questions(
                Questions(
                    listOf(
                        Question(
                            "order", "Which order should the wish list start in?", listOf(
                                QuestionOption("added", "Date added", "Newest first, like today"),
                                QuestionOption("price", "Price", "Lowest first")),
                            allowsSeveral = false, allowsText = true)))))

        val fix = AutomaticFix(FixState.Working, listOf(FixProblem.Check(FailedCheck("Browser tests"))), 1u, 3u)
        return Snapshot(
            cursor = Cursor("log", seq), chats = chats, runningTurns = turns.filter { it.end == null },
            openRequests = requests.toList(), openDecisions = emptyList(), runningWork = listOf(dev),
            projects = listOf(
                Project(
                    "gift", "Gift cards", "gift-chat", "claude", listOf("shop"), "/work", "ticket-40", true, false, true,
                    now - hour, now),
                Project(
                    "sizes", "Size guide", "sizes-chat", "claude", listOf("shop"), null, null, false, false, true,
                    now - hour, now - hour)),
            repositories = listOf(Repository("shop", "shop", "/work/shop", shop, RepositoryTrust.Trusted)),
            tasks = tasks, tickets = tickets,
            pullRequests = listOf(
                pullRequest(31, tasks[0], failed = false), pullRequest(32, tasks[1], failed = true, fix = fix),
                pullRequest(30, tasks[4], failed = false, state = PullRequestState.Merged)),
            worktrees = emptyList(), terminals = listOf(
                Terminal("dev", "gift", null, "pnpm dev", "/work", 80u, 24u, TerminalState.Running, now - hour),
                Terminal(
                    "tests", "gift", null, "", "/work/shop", 80u, 24u, TerminalState.Exited(TerminalExit(1)), now)),
            planLimits = listOf(
                PlanLimits(
                    "claude", listOf(
                        limit(PlanLimitKind.Session, 42.0, 1.41, 5u), limit(PlanLimitKind.Weekly, 68.0, 49.5, 168u)),
                    false, AutomaticWork.Allowed, now),
                PlanLimits(
                    "codex", listOf(limit(PlanLimitKind.Weekly, 31.0, 110.5, 168u)), false, AutomaticWork.Allowed, now)),
            webPages = listOf(WebPage("page", "gift", null, "gift-chat", null, 3000u, false, true)),
            services = listOf(Service(ServiceId.Linear, ServiceState.Connected, "you@example.com")),
            standingAnswers = listOf(
                StandingAnswer(
                    "merge", AskedFirst.Merge, AnswerPlace.Project("gift"), true,
                    UsersWords("gift-chat", "item", "You can merge these yourself"), now)),
            settings = ServerSettings("/work", listOf("/work", "/clients"), agentDefaults = emptyList()))
    }
}

/** Keeps everything in memory. */
class TestStorage(var saved: Saved = Saved()) : Storage {
    override fun load() = saved
    override fun save(saved: Saved) {
        this.saved = saved
    }
}

class TestKeys : DeviceKeys {
    private val keys = mutableMapOf("key" to DeviceKey.inMemory())
    override fun make(name: String) = DeviceKey.inMemory().also { keys[name] = it }
    override fun find(name: String) = keys[name]
    override fun remove(name: String) {
        keys.remove(name)
    }
}
