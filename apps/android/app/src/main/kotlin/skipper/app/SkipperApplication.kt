package skipper.app

import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import skipper.core.WebSocketTransport

class SkipperApplication : Application() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    lateinit var model: AppModel
        private set
    lateinit var notifier: Notifier
        private set

    /** Whether the app is on screen. */
    var isVisible = false
        private set

    override fun onCreate() {
        super.onCreate()
        model = AppModel(scope, FileStorage(filesDir), AndroidKeys(), ::WebSocketTransport)
        notifier = Notifier(this, model)
        followNetwork()
    }

    /** A connection does not survive the change from one network to another. */
    private fun followNetwork() {
        var last: Network? = null
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    scope.launch {
                        if (last != null && last != network) model.sessions.values.forEach { it.reconnect() }
                        else model.sessions.values.forEach { it.retryNow() }
                        last = network
                    }
                }
            })
    }

    fun becameVisible() {
        isVisible = true
        model.start()
        updateService()
    }

    fun becameHidden() {
        isVisible = false
        if (!staysConnected) model.stop()
    }

    private val staysConnected get() = model.saved.background && model.saved.servers.isNotEmpty()

    /** Can only be called while the app is on screen, because Android refuses to start it later. */
    fun updateService() {
        if (staysConnected) ConnectionService.start(this) else ConnectionService.stop(this)
    }
}
