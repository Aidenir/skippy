package skipper.core

import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.PublicKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.Serializable
import skipper.protocol.ClientMessage
import skipper.protocol.DeviceId
import skipper.protocol.Hello
import skipper.protocol.PROTOCOL_VERSION
import skipper.protocol.Pair as PairMessage
import skipper.protocol.PairingLink
import skipper.protocol.RefusedReason
import skipper.protocol.ServerMessage
import skipper.protocol.SignIn
import skipper.protocol.Welcome
import skipper.protocol.protocolJson
import skipper.protocol.signInText

/** A server this device is paired with. The private key is kept apart, under [keyName]. */
@Serializable
data class SavedServer(
    val id: String,
    val name: String,
    val address: String,
    val fingerprint: String,
    val deviceId: DeviceId,
    val keyName: String,
)

/** The private key this device uses with one server. */
class DeviceKey(private val privateKey: PrivateKey, private val publicKey: PublicKey) {
    /** Uncompressed, in standard base64. */
    fun publicKeyText(): String {
        val point = (publicKey as ECPublicKey).w
        fun bytes(number: java.math.BigInteger): ByteArray {
            val all = number.toByteArray()
            // Without the byte for the sign, and always 32 long.
            return if (all.size >= 32) all.copyOfRange(all.size - 32, all.size) else ByteArray(32 - all.size) + all
        }
        return encode(byteArrayOf(4) + bytes(point.affineX) + bytes(point.affineY))
    }

    /** ECDSA with SHA-256, DER encoded, in standard base64. */
    fun sign(text: String): String {
        val signature = Signature.getInstance("SHA256withECDSA")
        signature.initSign(privateKey)
        signature.update(text.encodeToByteArray())
        return encode(signature.sign())
    }

    private fun encode(bytes: ByteArray) = Base64.getEncoder().encodeToString(bytes)

    companion object {
        fun of(pair: KeyPair) = DeviceKey(pair.private, pair.public)

        /** Lives in memory only, for tests and examples. */
        fun inMemory(): DeviceKey {
            val generator = KeyPairGenerator.getInstance("EC")
            generator.initialize(ECGenParameterSpec("secp256r1"))
            return of(generator.generateKeyPair())
        }
    }
}

sealed class ConnectError(message: String) : Exception(message) {
    class Refused(val reason: RefusedReason) : ConnectError(
        when (reason) {
            RefusedReason.PairingFailed ->
                "The pairing link is wrong, already used or more than five minutes old. Make a new one."
            RefusedReason.SignInFailed, RefusedReason.DeviceRemoved ->
                "This phone is no longer paired with the server. Pair it again."
            RefusedReason.UnsupportedProtocol -> "The app and the server do not fit together. Update both."
            RefusedReason.BadMessage -> "The server did not understand the app."
        })
    class ServerTooOld : ConnectError("The server is too old for this app. Update the server.")
    class ServerTooNew : ConnectError("This app is too old for the server. Update the app.")
    class Unexpected : ConnectError("The server sent something the app does not understand.")
}

/** What went wrong, in words for the user. */
fun describe(error: Throwable): String = when (error) {
    is TransportError, is ConnectError -> error.message.orEmpty()
    is kotlinx.coroutines.TimeoutCancellationException -> "The server did not answer in time."
    else -> "Something went wrong with the connection."
}

private const val HANDSHAKE_MILLIS = 20_000L

internal fun Transport.send(message: ClientMessage) =
    send(protocolJson.encodeToString(ClientMessage.serializer(), message))

internal suspend fun Transport.receiveMessage(): ServerMessage =
    (receive() as? Incoming.Text)?.message() ?: throw ConnectError.Unexpected()

/** Reads it on another thread, because the first message about a server can be large. */
internal suspend fun Incoming.Text.message(): ServerMessage = try {
    withContext(Dispatchers.Default) { protocolJson.decodeFromString(ServerMessage.serializer(), text) }
} catch (_: kotlinx.serialization.SerializationException) {
    throw ConnectError.Unexpected()
}

private suspend fun Transport.receiveHello(): Hello {
    val hello = (receiveMessage() as? ServerMessage.Hello)?.data ?: throw ConnectError.Unexpected()
    if (hello.newestProtocol < PROTOCOL_VERSION) throw ConnectError.ServerTooOld()
    if (hello.oldestProtocol > PROTOCOL_VERSION) throw ConnectError.ServerTooNew()
    return hello
}

private suspend fun Transport.signIn(
    hello: Hello, fingerprint: String, deviceId: DeviceId, key: DeviceKey,
): Welcome {
    val text = signInText(hello.challenge, fingerprint, deviceId, PROTOCOL_VERSION)
    send(ClientMessage.SignIn(SignIn(deviceId, PROTOCOL_VERSION, key.sign(text))))
    return when (val answer = receiveMessage()) {
        is ServerMessage.Welcome -> answer.data
        is ServerMessage.Refused -> throw ConnectError.Refused(answer.data.reason)
        else -> throw ConnectError.Unexpected()
    }
}

/** Opens the connection and signs in. */
internal suspend fun Transport.connect(server: SavedServer, key: DeviceKey): Welcome =
    withTimeout(HANDSHAKE_MILLIS) {
        val fingerprint = open()
        signIn(receiveHello(), fingerprint, server.deviceId, key)
    }

/**
 * Registers this device with the server in a pairing link. The connection only opens if the
 * certificate matches the link, so the code never reaches another server.
 */
suspend fun pair(
    link: PairingLink, deviceName: String, keyName: String, key: DeviceKey, connect: Connect,
): SavedServer {
    val transport = connect(link.address, link.fingerprint)
    try {
        return withTimeout(HANDSHAKE_MILLIS) {
            val fingerprint = transport.open()
            val hello = transport.receiveHello()
            transport.send(ClientMessage.Pair(PairMessage(link.code, deviceName, key.publicKeyText())))
            val deviceId = when (val answer = transport.receiveMessage()) {
                is ServerMessage.Paired -> answer.data.deviceId
                is ServerMessage.Refused -> throw ConnectError.Refused(answer.data.reason)
                else -> throw ConnectError.Unexpected()
            }
            val welcome = transport.signIn(hello, fingerprint, deviceId, key)
            SavedServer(keyName, welcome.serverName, link.address, link.fingerprint, deviceId, keyName)
        }
    } finally {
        transport.close()
    }
}
