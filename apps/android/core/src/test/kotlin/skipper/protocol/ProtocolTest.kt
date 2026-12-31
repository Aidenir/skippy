package skipper.protocol

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray

class ProtocolTest {
    /** Kotlin leaves out missing values, while Rust writes them as null. */
    private fun withoutNulls(value: JsonElement): JsonElement = when (value) {
        is JsonObject -> JsonObject(value.filterValues { it !is JsonNull }.mapValues { withoutNulls(it.value) })
        is JsonArray -> JsonArray(value.map(::withoutNulls))
        else -> value
    }

    /** The same files the Rust and Swift tests check, so that all sides are held to one format. */
    private fun <T> checkRoundTrip(type: KSerializer<T>, name: String) {
        val examples = protocolJson.parseToJsonElement(
            File("../../../crates/protocol/fixtures/$name").readText()).jsonArray
        assertTrue(examples.isNotEmpty())
        for (example in examples) {
            val decoded = protocolJson.decodeFromJsonElement(type, example)
            assertEquals(withoutNulls(example), withoutNulls(protocolJson.encodeToJsonElement(type, decoded)))
        }
    }

    @Test fun clientMessages() = checkRoundTrip(ClientMessage.serializer(), "client-messages.json")

    @Test fun serverMessages() = checkRoundTrip(ServerMessage.serializer(), "server-messages.json")

    @Test fun pairingLink() {
        val fingerprint = "ab".repeat(32)
        val text = "skipper://pair?address=[::1]:7420&fingerprint=$fingerprint&code=example-code"
        val link = assertNotNull(PairingLink.parse("$text\n"))
        assertEquals(PairingLink("[::1]:7420", fingerprint, "example-code"), link)
        assertTrue("example-code" !in link.toString())

        assertNull(PairingLink.parse(""))
        assertNull(PairingLink.parse("https://pair?address=a:1"))
        assertNull(PairingLink.parse(text.replace("&code=example-code", "")))
        assertNull(PairingLink.parse(text.replace("abab", "AB")))
        assertNull(PairingLink.parse("$text&code=other"))
    }

    @Test fun signInTextIsFixed() = assertEquals(
        "skipper-sign-in\nchallenge\nfingerprint\ndevice-1\n1",
        signInText("challenge", "fingerprint", "device-1", 1u))
}
