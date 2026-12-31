package skipper.core

import java.io.File
import java.nio.file.Files
import java.util.concurrent.Executors
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable
import skipper.protocol.*

/** The server from crates/server, with its agent that acts without a model. */
private class RealServer {
    private val program = File(System.getenv("SKIPPER_SERVER"))
    private val folder = Files.createTempDirectory("skipper-").toFile()
    private var process: Process? = null

    /** Stays the same when the server is started again, so that the app finds it. */
    private var address = "127.0.0.1:0"

    private fun command(vararg arguments: String) =
        ProcessBuilder(program.path, "--data-dir", folder.path, *arguments).apply {
            environment()["SKIPPER_FAKE_DELAY_MS"] = "50"
            redirectError(ProcessBuilder.Redirect.DISCARD)
        }

    fun start() {
        val agent = File(program.parentFile, "skipper-fake-agent").path
        process = command("run", "--listen", address, "--fake-agent", agent)
            .redirectOutput(ProcessBuilder.Redirect.DISCARD).start()
    }

    /** Ends it the hard way, with no time to clean up. */
    fun kill() {
        process?.destroyForcibly()?.waitFor()
    }

    suspend fun pairingLink(): PairingLink {
        repeat(50) {
            val pairing = command("pair").start()
            val link = PairingLink.parse(pairing.inputStream.bufferedReader().readText())
            pairing.waitFor()
            if (link != null) return link.also { address = it.address }
            delay(100)
        }
        error("The server gave no pairing link")
    }

    fun remove() {
        kill()
        folder.deleteRecursively()
    }
}

@EnabledIfEnvironmentVariable(named = "SKIPPER_SERVER", matches = ".+")
class RealServerTest {
    private val server = RealServer()
    private val thread = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(thread)
    private val connect: Connect = ::WebSocketTransport
    private val key = DeviceKey.inMemory()

    @AfterTest fun end() {
        scope.cancel()
        thread.close()
        server.remove()
    }

    private fun test(body: suspend CoroutineScope.() -> Unit) = runBlocking(thread) { withTimeout(50_000, body) }

    private suspend fun ServerSession.wait(until: (SessionState) -> Boolean) = state.first(until)

    private suspend fun session(): ServerSession {
        server.start()
        val saved = pair(server.pairingLink(), "Test phone", "key", key, connect)
        return ServerSession(saved, key, scope, connect).apply {
            start()
            wait { it.status == Status.Online }
        }
    }

    private suspend fun ServerSession.newChat(folder: String = System.getProperty("java.io.tmpdir")): ChatId {
        val create = CreateChat("fake", folder)
        return assertIs<CommandOutcome.ChatCreated>(perform(Command.CreateChat(create))).data.chatId
            .also { open(it) }
    }

    private fun Timeline?.said() = this?.items.orEmpty()
        .mapNotNull { (it.content as? ItemContent.AgentMessage)?.data?.text }.joinToString("")

    @Test fun aChatContinuesAfterTheServerIsKilledMidAnswer() = test {
        val session = session()
        val chatId = session.newChat()
        session.sendMessage(chatId, "count 60")
        session.chat(chatId).first { "5 " in it.timeline.said() }
        assertTrue("60 " !in session.chat(chatId).value.timeline.said())
        server.kill()
        session.wait { it.status != Status.Online }
        server.start()

        session.chat(chatId).first { "messages." in it.timeline.said() }
        session.wait { it.overview.chats[chatId]?.status == ChatStatus.Idle }
        val timeline = assertNotNull(session.chat(chatId).value.timeline)
        assertTrue(timeline.said().startsWith((1..60).joinToString("") { "$it " }))
        assertTrue(session.state.value.outgoing.isEmpty())

        // What the app pieced together is what the server has.
        val fresh = ServerSession(session.server, key, scope, connect)
        fresh.start()
        fresh.open(chatId)
        assertEquals(timeline.items, fresh.chat(chatId).first { it.timeline != null }.timeline?.items)
    }

    @Test fun aMessageSurvivesAPauseAndIsNotSentTwice() = test {
        val session = session()
        val chatId = session.newChat()
        session.sendMessage(chatId, "count 1")
        // Nothing can have confirmed it yet.
        session.stop()
        assertEquals(null, session.state.value.outgoing.single().failure)
        session.start()
        val chat = session.chat(chatId).first { "messages." in it.timeline.said() }
        assertEquals(1, chat.timeline!!.rows.filterIsInstance<TimelineRow.UserMessage>().size)
        session.wait { it.outgoing.isEmpty() }
    }

    @Test fun aTerminalGoesOnAfterTheServerIsKilled() = test {
        val session = session()
        val place = TerminalPlace.Folder(System.getProperty("java.io.tmpdir"))
        val opened = session.perform(Command.OpenTerminal(OpenTerminal(place, 80u, 24u)))
        val id = assertIs<CommandOutcome.TerminalOpened>(opened).data.terminalId
        session.wait { id in it.overview.terminals }
        val shown = MutableStateFlow("")
        val attachment = session.attach(id) { frame ->
            val text = frame.bytes.toString(Charsets.UTF_8)
            shown.value = if (frame.reset) text else shown.value + text
        }
        attachment.resize(TerminalSize(60, 20))
        session.wait { it.overview.terminals[id]?.size == TerminalSize(60, 20) }
        shown.first { it.isNotEmpty() }
        // Written so that what is typed does not look like what it prints.
        attachment.send("echo fi''rst\r".toByteArray())
        shown.first { "first" in it }

        server.kill()
        session.wait { it.status != Status.Online }
        server.start()
        session.wait { it.status == Status.Online }
        attachment.send("echo sec''ond; stty size\r".toByteArray())
        shown.first { "second" in it && "20 60" in it }

        attachment.send("exit 3\r".toByteArray())
        val ended = session.wait { it.overview.terminals[id]?.isRunning == false }.overview.terminals.getValue(id)
        assertEquals("The shell ended with code 3.", ended.ending)
        assertIs<CommandOutcome.Done>(session.perform(Command.CloseTerminal(CloseTerminal(id))))
        session.wait { id !in it.overview.terminals }
        attachment.detach()
    }

    @Test fun aFileThatChangedMeanwhileIsNotOverwritten() = test {
        val folder = Files.createTempDirectory("skipper-files-").toFile()
        try {
            val onDisk = File(folder, "notes.txt").apply { writeText("one") }
            val session = session()
            val file = OpenFile(FilesPlace.Chat(session.newChat(folder.path)), "notes.txt", session)
            file.reload()
            file.edit("mine")
            file.save()
            assertEquals("mine", onDisk.readText())
            assertTrue(!file.state.value.isEdited)

            file.edit("mine again")
            onDisk.writeText("theirs")
            file.save()
            assertEquals("theirs", onDisk.readText())
            assertEquals("theirs", assertIs<OpenFile.Conflict.Changed>(file.state.value.conflict).theirs.text)
            file.keepMine()
            assertEquals("mine again", onDisk.readText())
            assertEquals(null, file.state.value.conflict)

            file.edit("once more")
            onDisk.delete()
            file.save()
            assertIs<OpenFile.Conflict.Gone>(file.state.value.conflict)
            file.keepMine()
            assertEquals("once more", onDisk.readText())
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test fun aSubagentAsksAndStaysInTheHistory() = test {
        val session = session()
        val news = mutableListOf<News>()
        scope.launch { session.news.collect { news += it } }
        val chatId = session.newChat()
        session.sendMessage(chatId, "subagent")
        val request = session.wait { it.overview.requests(chatId).isNotEmpty() }.overview.requests(chatId).first()
        assertNotNull(request.subagentId)
        assertIs<Attention.Asked>(session.state.value.overview.needsYou.single())
        val answer = Answer.Permission(PermissionAnswer("yes"))
        assertEquals(
            CommandOutcome.Done, session.perform(Command.AnswerRequest(AnswerRequest(request.id, answer))))
        session.wait { it.overview.chats[chatId]?.status == ChatStatus.Idle && !it.overview.isWorking(chatId) }

        val rows = assertNotNull(session.chat(chatId).value.timeline).rows
        assertTrue(rows.any { it is TimelineRow.Answered && it.answer == answer })
        assertTrue(rows.any { it is TimelineRow.Subagent && it.rows.isNotEmpty() })
        delay(50)
        assertEquals(listOf(News.Kind.NeedsYou, News.Kind.Finished), news.map { it.kind })
    }

    @Test fun aPairingLinkWorksOnceAndOnlyForItsServer() = test {
        server.start()
        val link = server.pairingLink()
        val wrong = link.copy(fingerprint = "0".repeat(64))
        assertIs<TransportError.WrongServer>(runCatching { pair(wrong, "Test", "key", key, connect) }.exceptionOrNull())
        // The code did not reach anyone, so it still works.
        pair(link, "Test", "key", key, connect)
        val again = runCatching { pair(link, "Test", "key", key, connect) }.exceptionOrNull()
        assertEquals(RefusedReason.PairingFailed, assertIs<ConnectError.Refused>(again).reason)
    }

    @Test fun aRemovedPhoneStops() = test {
        val session = session()
        session.perform(Command.RemoveDevice(RemoveDevice(session.server.deviceId)))
        assertTrue(session.wait { it.status is Status.Stopped }.status is Status.Stopped)
        assertIs<CommandOutcome.Failed>(session.perform(Command.UpdateServer))
    }

    @Test fun aFileGoesWithAMessage() = test {
        val session = session()
        val chatId = session.newChat()
        val data = ByteArray(1_500_000) { it.toByte() }
        val file = Attachment(ServerSession.newId(), "photo.png", "image/png", data.size.toULong())
        assertEquals(null, session.upload(data, file))
        session.sendMessage(chatId, "count 1", listOf(file))
        val chat = session.chat(chatId).first { it.timeline.said().contains("messages.") }
        val message = chat.timeline!!.rows.filterIsInstance<TimelineRow.UserMessage>().single()
        assertEquals(listOf(file), message.message.attachments)
    }
}
