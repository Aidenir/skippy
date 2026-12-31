package skipper.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import skipper.protocol.*

class CoreTest {
    private fun item(id: String, position: Int, content: ItemContent, parent: String? = null) =
        Item(id, "chat", "turn", parent, position.toULong(), position.toULong(), content)

    private fun text(text: String) = ItemContent.AgentMessage(AgentText(text, emptyList(), false))

    private fun tool(kind: ToolKind, status: ToolStatus = ToolStatus.Succeeded) = ItemContent.ToolCall(
        ToolCall(title = "Title", kind = kind, status = status, content = emptyList(), locations = emptyList()))

    private fun page(vararg items: Item, more: Boolean = false) =
        ChatItems("chat", items.toList(), emptyList(), emptyList(), more)

    @Test fun textIsAppendedToItsItemOnly() {
        val timeline = Timeline(page(item("a", 1, text("One")), item("b", 2, text("Two"))))
            .with(TextAppended("chat", "b", " more")).with(TextAppended("chat", "gone", "x"))
        assertEquals(listOf("One", "Two more"), timeline.rows.map { (it as TimelineRow.AgentMessage).message.text })
    }

    @Test fun aDeliveredMessageMoves() {
        val timeline = Timeline(page(item("a", 1, text("A")), item("b", 2, text("B"))))
            .with(item("a", 3, text("A")))
        assertEquals(listOf("b", "a"), timeline.items.map { it.id })
    }

    @Test fun anItemFromAPartThatIsNotLoadedWaits() {
        val timeline = Timeline(page(item("b", 5, text("B")), more = true))
        assertEquals(timeline, timeline.with(item("a", 1, text("A"))))
        assertEquals(listOf("a", "b"), timeline.withOlder(page(item("a", 1, text("A")))).items.map { it.id })
    }

    @Test fun toolCallsInARowAreOneLine() {
        val rows = Timeline(page(
            item("a", 1, tool(ToolKind.Read)), item("b", 2, tool(ToolKind.Read)),
            item("c", 3, tool(ToolKind.Execute)), item("d", 4, text("Done")))).rows
        assertEquals("Read 2 files, ran 1 command", summary((rows[0] as TimelineRow.Activity).items))
        assertEquals(2, rows.size)
        assertEquals("Title", summary(listOf(item("e", 5, tool(ToolKind.Edit, ToolStatus.Running)))))
    }

    @Test fun markdown() {
        val blocks = markdownBlocks("# Title\nText\nmore\n\n- one\n  1. two\n> said\n```kt\nval a\n\n- b\n```\n---")
        assertEquals(
            listOf(
                MarkdownBlock.Heading(1, "Title"), MarkdownBlock.Paragraph("Text\nmore"),
                MarkdownBlock.ListItem("•", 0, "one"), MarkdownBlock.ListItem("1.", 1, "two"),
                MarkdownBlock.Quote("said"), MarkdownBlock.Code("val a\n\n- b"), MarkdownBlock.Rule),
            blocks)
        assertEquals(
            listOf(MarkdownBlock.Table(listOf("a", "b"), listOf(listOf("1|2", "")))),
            markdownBlocks("| a | b |\n|---|:-:|\n| 1\\|2 |"))
        assertEquals(listOf(MarkdownBlock.Code("unfinished")), markdownBlocks("```\nunfinished"))
    }

    @Test fun wordsWithAMarkCanBeCompleted() {
        fun find(text: String) = Completion.find(text, text.length)
        assertEquals(Completion(Completion.Kind.File, "src/or", 8, 15), find("Look at @src/or"))
        assertEquals(Completion(Completion.Kind.Command, "rev", 0, 4), find("/rev"))
        for (text in listOf("/usr/bin", "Then /rev", "me@example.com", "@done ", "")) assertNull(find(text))
        assertEquals(Completion(Completion.Kind.File, "or", 4, 7), Completion.find("See @or now", 7))
        assertNull(Completion.find("See @old.kt", 6))

        val commands = listOf("preview", "review", "commit").map { AgentCommand(it, "") }
        val found = AgentOptions(emptyList(), commands).commands("Rev")
        assertEquals(listOf("review", "preview"), found.map { it.name })
    }

    @Test fun lastingAnswersShowWhereTheyCount() {
        val task = StandingAnswer("a", AskedFirst.Merge, AnswerPlace.Task("task"), true, null, 1u)
        val everywhere = StandingAnswer("b", AskedFirst.PaidUsage, AnswerPlace.Server, false, null, 2u)
        val overview = Overview(tasks = mapOf("task" to ProjectTask(
            "task", "p", title = "Task", description = "", status = TaskStatus.Working, createdAt = 0u, updatedAt = 0u)))
            .applying(Change.StandingAnswer(task)).applying(Change.StandingAnswer(everywhere))
        assertEquals(listOf(task), overview.standingAnswers("p"))
        assertEquals(listOf(everywhere), overview.otherStandingAnswers)
        val removed = overview.applying(Change.StandingAnswerRemoved(StandingAnswerRemoved("a")))
        assertTrue(removed.standingAnswers("p").isEmpty())
    }

    @Test fun olderServersHaveOneStartFolder() {
        val old = ServerSettings("/a", agentDefaults = emptyList())
        assertEquals(listOf("/a"), old.foldersToStartIn)
        assertEquals(EditSettings(startFolder = "/b"), old.adding("/b"))
        val new = old.copy(startFolders = listOf("/b", "/a"))
        assertEquals(listOf("/a", "/b"), new.foldersToStartIn)
        assertEquals(EditSettings(addStartFolder = "/c"), new.adding("/c"))
    }

    @Test fun onlyWebLinksOpen() {
        assertEquals(
            listOf(
                Span("Run "), Span("a*b*", code = true), Span(" on "), Span("this", bold = true), Span(", see "),
                Span("docs", link = "https://a.example/x"), Span(" or "),
                Span("https://b.example", link = "https://b.example"), Span(".")),
            markdownSpans("Run `a*b*` on **this**, see [docs](https://a.example/x) or https://b.example."))
        assertNull(markdownSpans("[x](file:///etc) [y](intent:z)").firstOrNull { it.link != null })
        assertEquals(listOf(Span("2 * 3 * 4")), markdownSpans("2 * 3 * 4"))
    }

    private fun pullRequest(vararg blockers: MergeBlocker, merge: MergeProgress? = null) = PullRequest(
        id = "pr", projectId = "p", taskId = "t", repository = GitHubRepository("github.com", "a/b"), number = 7u,
        url = "", merge = merge, updatedAt = 1u, details = PullRequestDetails(
            title = "Title", state = PullRequestState.Open, draft = false, branch = "b", targetBranch = "main",
            commit = "c", checks = listOf(Check("Tests", CheckStatus.Failed, required = true)),
            openComments = emptyList(), blockers = blockers.toList(), mergeMethods = listOf(MergeMethod.Squash)))

    @Test fun whatAPullRequestWaitsFor() {
        val stuck = pullRequest(MergeBlocker.ReviewNeeded, MergeBlocker.ChecksFailed)
        assertEquals("1 check failed", stuck.summary)
        assertEquals(listOf("1 check failed", "needs a review"), stuck.reasonsToWait)
        assertFalse(stuck.isReady)
        assertTrue(pullRequest().isReady)
        assertFalse(pullRequest(merge = MergeProgress.Requested).isReady)
        assertTrue(pullRequest(merge = MergeProgress.Failed(MergeFailure("No"))).isReady)
    }

    @Test fun newsComesOnce() {
        val decision = Decision(
            id = "d", kind = DecisionKind.Other, text = "Go on?", options = emptyList(), createdAt = 1u,
            state = DecisionState.Open)
        val overview = Overview()
        val news = overview.news(Change.Decision(decision))
        assertEquals("Go on?", news?.text)
        val after = overview.applying(Change.Decision(decision))
        assertNull(after.news(Change.Decision(decision)))
        assertEquals(listOf<Attention>(Attention.Decide(decision)), after.needsYou)
        assertTrue(after.applying(Change.Decision(decision.copy(state = DecisionState.Withdrawn))).needsYou.isEmpty())
    }

    @Test fun addressesOfRepositories() {
        for (yes in listOf("https://github.com/a/b", "git@github.com:a/b.git", "a/b")) assertTrue(isRepositoryAddress(yes))
        for (no in listOf("", "~/git/a", "/work/a", "a", "https://", "a b/c", "../x")) assertFalse(isRepositoryAddress(no))
    }

    @Test fun durations() = assertEquals(
        listOf("5m", "1h 24m", "2d 1h", "0m"),
        listOf(5L, 84, 2940, -3).map { shortDuration(it * 60_000) })

    @Test fun aTerminalFrameStaysTheSame() {
        val output = TerminalFrame.Output(0x01020304u, 5uL, true, byteArrayOf(27, 91))
        assertEquals(listOf<Byte>(2, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 5, 27, 91), output.encoded().toList())
        val read = TerminalFrame.parse(output.encoded()) as TerminalFrame.Output
        assertEquals(output.channel to output.position, read.channel to read.position)
        assertTrue(read.reset)
        assertEquals(output.bytes.toList(), read.bytes.toList())
        assertEquals(
            listOf<Byte>(3, 0, 0, 0, 7, 97), TerminalFrame.Input(7u, byteArrayOf(97)).encoded().toList())
        assertNull(TerminalFrame.parse(byteArrayOf(1, 0, 0, 0, 1, 0)))
        assertNull(TerminalFrame.parse(byteArrayOf(9, 0, 0, 0, 1)))
    }

    @Test fun onlyTheServerAnswersPrograms() {
        val answers = listOf(
            "\u001b[12;40R", "\u001b[?1;2c", "\u001b[>0;100;0c", "\u001b[0n", "\u001b[?2004;1\$y", "\u001b[?0u",
            "\u001b[8;24;80t", "\u001b]11;rgb:1c1c/1919/1717\u001b\\", "\u001bP1\$r0m\u001b\\", "\u001b[0n\u001b[1;1R")
        for (answer in answers) assertTrue(isTerminalAnswer(answer.toByteArray()), answer.drop(1))
        val keys = listOf(
            "a", "\r", "\u001b", "\u001b[A", "\u001bOA", "\u001b[1;5C", "\u001b[3~", "\u0003", "\u001b[200~hi\u001b[201~", "é")
        for (key in keys) assertFalse(isTerminalAnswer(key.toByteArray()), key.drop(1))
    }
}
