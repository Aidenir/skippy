package skipper.protocol

import kotlinx.serialization.json.Json

/** The newest protocol version these types describe. */
const val PROTOCOL_VERSION: UInt = 3u

/** Reads and writes messages the way the server does. */
val protocolJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
}

/** What the server shows when a device should be paired. Matches `PairingLink` in `crates/protocol`. */
data class PairingLink(
    /** Host and port, such as `127.0.0.1:7420` or `[::1]:7420`. */
    val address: String,
    /** SHA-256 of the server's certificate in DER form, as lowercase hex. */
    val fingerprint: String,
    /** Works once, for five minutes. */
    val code: String,
) {
    /** Leaves out the code, so that it cannot end up in a log. */
    override fun toString() = "PairingLink($address)"

    companion object {
        private const val PREFIX = "skipper://pair?"

        /** Returns null when the text is not a valid pairing link. */
        fun parse(text: String): PairingLink? {
            val trimmed = text.trim()
            if (!trimmed.startsWith(PREFIX)) return null
            val values = mutableMapOf<String, String>()
            for (pair in trimmed.removePrefix(PREFIX).split('&')) {
                val (key, value) = pair.split('=', limit = 2).takeIf { it.size == 2 } ?: return null
                if (value.isEmpty() || values.put(key, value) != null) return null
            }
            val fingerprint = values["fingerprint"] ?: return null
            if (fingerprint.length != 64 || !fingerprint.all { it in '0'..'9' || it in 'a'..'f' }) return null
            return PairingLink(values["address"] ?: return null, fingerprint, values["code"] ?: return null)
        }
    }
}

/**
 * The text a device signs to sign in, with ECDSA on P-256 and SHA-256. The fingerprint has to be
 * the one of the certificate on this connection, after checking it against the one from pairing.
 */
fun signInText(challenge: String, fingerprint: String, deviceId: DeviceId, protocolVersion: UInt) =
    "skipper-sign-in\n$challenge\n$fingerprint\n$deviceId\n$protocolVersion"
