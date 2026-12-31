package skipper.app

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.spec.ECGenParameterSpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import skipper.core.DeviceKey
import skipper.core.SavedServer

/** Whether the app is light or dark. */
enum class Look(val title: String) { System("Same as the phone"), Light("Light"), Dark("Dark") }

/** What the app keeps between starts. */
@Serializable
data class Saved(
    val servers: List<SavedServer> = emptyList(),
    val currentId: String? = null,
    val look: Look = Look.System,
    /** Stay connected while the app is not on screen, to tell when an agent needs the user. */
    val background: Boolean = true,
    /** Also tell when an agent is done. */
    val tellsFinished: Boolean = true,
)

interface Storage {
    fun load(): Saved
    fun save(saved: Saved)
}

/** In the app's own folder, which other apps cannot read. */
class FileStorage(folder: File) : Storage {
    private val file = AtomicFile(File(folder, "skipper.json"))
    private val json = Json { ignoreUnknownKeys = true }

    override fun load(): Saved = try {
        json.decodeFromString(Saved.serializer(), file.readFully().decodeToString())
    } catch (_: FileNotFoundException) {
        Saved()
    }

    override fun save(saved: Saved) {
        val stream = file.startWrite()
        try {
            stream.write(json.encodeToString(Saved.serializer(), saved).encodeToByteArray())
            file.finishWrite(stream)
        } catch (error: java.io.IOException) {
            file.failWrite(stream)
            throw error
        }
    }
}

/** The private keys of this phone, one for each server. */
interface DeviceKeys {
    fun make(name: String): DeviceKey

    /** Null when it is gone. */
    fun find(name: String): DeviceKey?
    fun remove(name: String)
}

/** Kept by Android, in the phone's secure hardware where there is some. Nothing can read them out. */
class AndroidKeys : DeviceKeys {
    private val store = KeyStore.getInstance(STORE).apply { load(null) }

    override fun make(name: String): DeviceKey {
        val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, STORE)
        generator.initialize(
            KeyGenParameterSpec.Builder(name, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .build())
        return DeviceKey.of(generator.generateKeyPair())
    }

    override fun find(name: String): DeviceKey? {
        val key = store.getKey(name, null) as? PrivateKey ?: return null
        return DeviceKey(key, store.getCertificate(name).publicKey)
    }

    override fun remove(name: String) = store.deleteEntry(name)

    private companion object {
        const val STORE = "AndroidKeyStore"
    }
}
