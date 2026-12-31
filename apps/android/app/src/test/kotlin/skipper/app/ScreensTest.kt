package skipper.app

import android.app.Application
import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertTrue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import skipper.app.ui.Root
import skipper.protocol.*

/** Uses the app like a person would, and keeps a picture of each screen to look at. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class, sdk = [36], qualifiers = "w411dp-h891dp-night-xhdpi")
class ScreensTest {
    @get:Rule val app = createAndroidComposeRule<ComponentActivity>()

    private val example = Example()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val storage = TestStorage(Saved(servers = listOf(example.saved), currentId = "home"))
    private lateinit var model: AppModel

    @AfterTest fun end() = scope.cancel()

    private fun start() {
        model = AppModel(scope, storage, TestKeys(), example::connect)
        app.setContent { Root(model) }
        app.runOnUiThread { model.start() }
    }

    private fun waitFor(text: String) = waitUntil {
        app.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun waitUntil(isTrue: () -> Boolean) = try {
        app.waitUntil(20_000) {
            // The answers of the server arrive on another thread, so this has to let them in.
            app.waitForIdle()
            isTrue()
        }
    } catch (error: ComposeTimeoutException) {
        picture("failed")
        throw AssertionError("Waited in vain. The app sent ${example.commands} and says ${model.alert}", error)
    }

    private fun tap(text: String) {
        waitFor(text)
        app.onAllNodesWithText(text).onFirst().performClick()
    }

    private fun picture(name: String) {
        app.waitForIdle()
        val folder = File(System.getProperty("screenshots") ?: return).apply { mkdirs() }
        // The whole screen, because a menu or a sheet is a window of its own.
        val image = InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot() ?: return
        File(folder, "$name.png").outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test fun anAnswerFromTheFirstScreenReachesTheServer() {
        start()
        waitFor("npm install qrcode")
        picture("needs-you")
        tap("Allow")
        waitUntil { app.onAllNodesWithText("npm install qrcode").fetchSemanticsNodes().isEmpty() }
        val answer = example.commands.filterIsInstance<Command.AnswerRequest>().single().data
        assertEquals(Answer.Permission(PermissionAnswer("yes")), answer.answer)
    }

    @Test fun aQuestionNeedsAChoiceFirst() {
        start()
        waitFor("Which order should the wish list")
        app.onNodeWithText("Answer").performScrollTo().assertIsNotEnabled()
        tap("Price")
        app.onNodeWithText("Answer").performScrollTo().performClick()
        waitUntil { example.commands.isNotEmpty() }
        val answer = assertIs<Command.AnswerRequest>(example.commands.single()).data.answer
        assertEquals(Answer.Questions(QuestionsAnswer(listOf(QuestionAnswer("order", listOf("price"))))), answer)
    }

    @Test fun aProjectShowsItsChatAndTasks() {
        start()
        tap("Trips")
        waitFor("Size guide")
        picture("trips")
        tap("Gift cards")
        waitFor("Ask, or give it new work")
        waitFor("I split the work")
        picture("trip-chat")
        tap("Tasks")
        waitFor("Email the card to the recipient")
        picture("tasks")
        tap("Email the card to the recipient")
        waitFor("Start it")
        picture("task-not-started")
        tap("Start it")
        waitUntil { example.commands.any { it is Command.StartTask } }
    }

    @Test fun mergingAsksFirst() {
        start()
        waitFor("npm install qrcode")
        app.runOnUiThread { model.open(Screen.TaskScreen("task-1")) }
        waitFor("Each card now has its own balance")
        picture("task")
        tap("Changes")
        tap("total.ts")
        waitFor("const paid")
        picture("changes")
        app.runOnUiThread { model.back() }
        tap("Merge")
        waitFor("Merge #31 into main?")
        assertTrue(example.commands.none { it is Command.MergePullRequest })
        picture("merge")
        app.onAllNodesWithText("Merge").onLast().performClick()
        waitUntil { example.commands.isNotEmpty() }
        assertEquals("abc", assertIs<Command.MergePullRequest>(example.commands.single()).data.commit)
    }

    @Test fun filesAndCommandsCompleteWhileWriting() {
        start()
        tap("Chats")
        tap("Why is the build slow?")
        val field = { app.onNodeWithContentDescription("Give it some work") }
        waitFor("Give it some work")
        field().performTextInput("/rev")
        waitFor("Looks for mistakes")
        app.onNodeWithText("/review [file]").performClick()
        field().performTextInput("@tot")
        waitFor("src/orders/total.ts")
        picture("completion")
        app.onNodeWithText("src/orders/total.ts").performClick()
        app.onNodeWithContentDescription("Send").performClick()
        waitUntil { example.commands.any { it is Command.SendMessage } }
        val sent = example.commands.filterIsInstance<Command.SendMessage>().single().data.text
        assertEquals("/review @src/orders/total.ts", sent)
    }

    // What a terminal shows needs a phone, so scripts/try-on-phone.py tries that.
    @Test fun aTerminalStartsWhereTheChatWorks() {
        start()
        tap("Trips")
        tap("Gift cards")
        waitFor("I split the work")
        app.onNodeWithContentDescription("More").performClick()
        tap("Terminals")
        waitFor("pnpm dev")
        waitFor("The shell ended with code 1.")
        picture("terminals")
        tap("New terminal")
        waitUntil { example.commands.any { it is Command.OpenTerminal } }
        val opened = example.commands.filterIsInstance<Command.OpenTerminal>().single().data
        assertEquals(TerminalPlace.Project("gift"), opened.place)
    }

    @Test fun aFileCanBeEdited() {
        start()
        tap("Trips")
        tap("Gift cards")
        waitFor("I split the work")
        app.onNodeWithContentDescription("More").performClick()
        tap("Files")
        waitFor("README.md")
        picture("files")
        tap("src")
        tap("total.ts")
        waitFor("export function total")
        picture("file")
        tap("Edit")
        app.onNodeWithContentDescription("Text of the file").performTextInput("// Later\n")
        // Leaving keeps what was typed.
        waitFor("Save")
        app.runOnUiThread { model.back() }
        waitFor("Not saved yet")
        tap("total.ts")
        waitFor("Later")
        picture("file-edited")
        tap("Save")
        waitUntil { example.commands.any { it is Command.SaveFile } }
        val saved = example.commands.filterIsInstance<Command.SaveFile>().single().data
        assertEquals("src/total.ts", saved.path)
        assertEquals("1", saved.version)
        assertTrue("// Later" in saved.text && "sum(order.lines)" in saved.text)
        waitFor("Done")
    }

    @Test fun whatWasAllowedCanBeTakenBack() {
        start()
        tap("Trips")
        tap("Gift cards")
        tap("Tasks")
        waitFor("What you allowed")
        app.onNodeWithText("Take back").performScrollTo()
        picture("allowed")
        app.onNodeWithText("Take back").performClick()
        waitUntil { example.commands.any { it is Command.RemoveStandingAnswer } }
    }

    @Test fun aTripWithoutTasksShowsWhatWasAllowed() {
        start()
        tap("Trips")
        tap("Size guide")
        waitFor("Ask, or give it new work")
        app.onNodeWithText("Details").assertDoesNotExist()
        example.change(Change.StandingAnswer(
            StandingAnswer("sizes", AskedFirst.Merge, AnswerPlace.Project("sizes"), true, null, 1u)))
        tap("Details")
        waitFor("What you allowed")
    }

    /** Android can have ended the app since, so that nothing is known about the chat yet. */
    @Test fun aNotificationThatStartsTheAppOpensTheTask() {
        model = AppModel(scope, storage, TestKeys(), example::connect)
        model.openFromOutside("home", "task-1-chat")
        app.setContent { Root(model) }
        app.runOnUiThread { model.start() }
        waitFor("Each card now has its own balance")
        waitFor("Ready to merge")
    }

    @Test fun aMessageShowsUpInTheChat() {
        start()
        tap("Chats")
        waitFor("Why is the build slow?")
        picture("chats")
        tap("Why is the build slow?")
        waitFor("Give it some work")
        app.onNodeWithContentDescription("Give it some work").performTextInput("Look at the cache")
        app.onNodeWithContentDescription("Send").performClick()
        waitFor("Look at the cache")
        assertEquals("Look at the cache", example.commands.filterIsInstance<Command.SendMessage>().single().data.text)
        waitUntil { model.session?.state?.value?.outgoing?.isEmpty() == true }
        assertTrue(model.drafts.isEmpty())
    }

    @Test fun aProjectStartsFromATicket() {
        start()
        waitFor("npm install qrcode")
        app.runOnUiThread { model.open(Screen.NewWork(isProject = true)) }
        waitFor("Let people follow a product")
        picture("new-trip")
        app.onNodeWithText("Let people follow a product").performScrollTo().performClick()
        waitFor("SHOP-60  Let people")
        picture("new-trip-ticket")
        app.onNodeWithText("Agents can use every repository", substring = true).performScrollTo()
        app.onNodeWithText("/work").assertExists()
        app.onNodeWithText("Start").performClick()
        waitUntil { example.commands.any { it is Command.SendMessage } }
        val created = example.commands.filterIsInstance<Command.CreateProject>().single().data
        assertEquals("ticket-60", created.ticketId)
        assertEquals("/work", created.startFolder)
        assertEquals("Start on SHOP-60.", example.commands.filterIsInstance<Command.SendMessage>().single().data.text)
        waitFor("Ask, or give it new work")
    }

    @Test fun aQuickChatStartsInAnotherFolder() {
        start()
        waitFor("npm install qrcode")
        app.runOnUiThread { model.open(Screen.NewWork(isProject = false)) }
        waitFor("Start folder")
        app.onNodeWithText("Change").performScrollTo().performClick()
        waitFor("clients")
        waitFor("shop")
        picture("start-folder")
        app.onNodeWithText("shop").performScrollTo().performClick()
        waitFor("Keep it in the list of start folders")
        app.onNodeWithText("Start").performClick()
        waitUntil { example.commands.any { it is Command.CreateChat } }
        assertEquals("/work/shop", example.commands.filterIsInstance<Command.CreateChat>().single().data.folder)
        val edit = example.commands.filterIsInstance<Command.EditSettings>().single().data
        assertEquals(EditSettings(addStartFolder = "/work/shop"), edit)
    }

    @Test fun settings() {
        start()
        tap("Settings")
        waitFor("Stay connected in the background")
        picture("settings")
        app.onNodeWithText("Light").performScrollTo().performClick()
        assertEquals(Look.Light, storage.saved.look)
        tap("Needs you")
        waitFor("npm install qrcode")
        picture("needs-you-light")
    }

    @Test fun aLinkFromOutsideOnlyPairsAfterAYes() {
        storage.saved = Saved()
        start()
        waitFor("Connect to your server")
        picture("pair")
        app.runOnUiThread { model.offeredLink = PairingLink("home:7420", "f".repeat(64), "code") }
        waitFor("Pair with home:7420?")
        assertTrue(storage.saved.servers.isEmpty())
        app.onNode(hasText("Pair")).performClick()
        waitFor("npm install qrcode")
        assertNotNull(storage.saved.currentId)
    }
}
