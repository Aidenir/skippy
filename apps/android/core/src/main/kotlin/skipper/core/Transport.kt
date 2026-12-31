package skipper.core

import java.io.IOException
import java.net.Proxy
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager
import kotlinx.coroutines.channels.Channel
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString

/** What a server sent. */
sealed interface Incoming {
    class Text(val text: String) : Incoming
    class Bytes(val bytes: ByteArray) : Incoming
}

/** One connection to a server. */
interface Transport {
    /** Connects, and returns the fingerprint of the certificate that the server showed. */
    suspend fun open(): String

    fun send(text: String)

    fun send(bytes: ByteArray)

    /** The next message. Fails when the connection ends. */
    suspend fun receive(): Incoming

    fun close()
}

/** Makes a connection to an address, which only opens for the certificate with the fingerprint. */
typealias Connect = (address: String, fingerprint: String) -> Transport

sealed class TransportError(message: String) : Exception(message) {
    class BadAddress : TransportError("The server's address is not valid.")
    class WrongServer : TransportError(
        "Another server answered at this address. Its certificate is not the one from pairing.")
    class Unreachable(reason: String) : TransportError("The server could not be reached. $reason".trim())
    class Closed : TransportError("The connection was closed.")
}

class WebSocketTransport(address: String, private val fingerprint: String) : Transport {
    private val request = try {
        Request.Builder().url("https://$address/").build()
    } catch (_: IllegalArgumentException) {
        throw TransportError.BadAddress()
    }
    private val opened = Channel<Unit>(1)
    private val incoming = Channel<Incoming>(Channel.UNLIMITED)
    private var socket: WebSocket? = null

    override suspend fun open(): String {
        val trust = PinnedCertificate(fingerprint)
        val tls = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), SecureRandom()) }
        val client = base.newBuilder()
            .sslSocketFactory(tls.socketFactory, trust)
            // The certificate is checked itself, so it does not matter which name is in it.
            .hostnameVerifier { _, _ -> true }
            .build()
        socket = client.newWebSocket(request, Listener())
        opened.receive()
        return fingerprint
    }

    override fun send(text: String) {
        socket?.send(text)
    }

    override fun send(bytes: ByteArray) {
        socket?.send(bytes.toByteString())
    }

    override suspend fun receive(): Incoming = incoming.receive()

    override fun close() {
        // Nobody waits for the server to say goodbye.
        socket?.cancel()
        end(TransportError.Closed())
    }

    private fun end(error: Exception) {
        opened.close(error)
        incoming.close(error)
    }

    private inner class Listener : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            opened.trySend(Unit)
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            incoming.trySend(Incoming.Text(text))
        }

        override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
            incoming.trySend(Incoming.Bytes(bytes.toByteArray()))
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(NORMAL, null)
            end(TransportError.Closed())
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            val causes = generateSequence(t) { it.cause }.take(8)
            end(
                when {
                    causes.any { it is WrongCertificate } -> TransportError.WrongServer()
                    t is IOException -> TransportError.Unreachable(t.message.orEmpty())
                    else -> TransportError.Unreachable("")
                })
        }
    }

    private companion object {
        const val NORMAL = 1000

        /** Shares its threads between connections. */
        val base: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .proxy(Proxy.NO_PROXY)
                .connectTimeout(10, TimeUnit.SECONDS)
                .readTimeout(0, TimeUnit.SECONDS)
                // Notices a connection that is gone without a word.
                .pingInterval(30, TimeUnit.SECONDS)
                .retryOnConnectionFailure(false)
                .build()
        }
    }
}

private class WrongCertificate : CertificateException("Not the certificate from pairing")

/** Accepts exactly one certificate, whoever signed it. */
private class PinnedCertificate(private val fingerprint: String) : X509TrustManager {
    override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
        val shown = chain.firstOrNull() ?: throw WrongCertificate()
        val hash = MessageDigest.getInstance("SHA-256").digest(shown.encoded)
        if (hash.joinToString("") { "%02x".format(it) } != fingerprint) throw WrongCertificate()
    }

    override fun checkClientTrusted(chain: Array<X509Certificate>, authType: String) =
        throw CertificateException("Not a server")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}
