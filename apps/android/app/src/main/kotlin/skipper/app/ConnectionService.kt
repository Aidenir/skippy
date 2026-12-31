package skipper.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import androidx.compose.runtime.snapshotFlow
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.net.toUri
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import skipper.core.News
import skipper.core.ServerSession

/**
 * Keeps the app alive, and with it the connections. Skipper has no service on the internet that
 * could wake the phone, so this is how it hears from the user's own server.
 */
class ConnectionService : Service() {
    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = application as SkipperApplication
        // Older versions of Android do not ask what it is for.
        val type = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
        ServiceCompat.startForeground(this, Notifier.CONNECTION_ID, app.notifier.connection(), type)
        // Also after Android ended the app to get memory, and started the service again.
        app.model.start()
        return START_STICKY
    }

    companion object {
        fun start(context: Context) =
            ContextCompat.startForegroundService(context, Intent(context, ConnectionService::class.java))

        fun stop(context: Context) {
            context.stopService(Intent(context, ConnectionService::class.java))
        }
    }
}

/** Tells about news while the app is not on screen, and takes it back once it is dealt with. */
class Notifier(private val app: SkipperApplication, private val model: AppModel) {
    private val manager = app.getSystemService(NotificationManager::class.java)

    init {
        fun channel(id: String, name: String, importance: Int) =
            manager.createNotificationChannel(NotificationChannel(id, name, importance))
        channel(NEEDS_YOU, "An agent needs you", NotificationManager.IMPORTANCE_HIGH)
        channel(FINISHED, "An agent is done", NotificationManager.IMPORTANCE_DEFAULT)
        channel(CONNECTION, "Staying connected", NotificationManager.IMPORTANCE_MIN)
        model.scope.launch {
            snapshotFlow { model.sessions.values.toList() }.collectLatest { sessions ->
                coroutineScope { for (session in sessions) follow(session) }
            }
        }
    }

    private fun CoroutineScope.follow(session: ServerSession): Job = launch {
        launch { session.news.collect { show(it, session) } }
        // What was answered on another device no longer needs a notification here.
        session.state.map { it.overview.openRequests.values.map { request -> request.chatId }.toSet() }
            .distinctUntilChanged().collect { asking ->
                for (shown in manager.activeNotifications) {
                    val chatId = shown.tag?.removePrefix(tag(session, NEEDS_YOU, ""))
                    if (chatId != null && chatId != shown.tag && chatId.isNotEmpty() && chatId !in asking) {
                        manager.cancel(shown.tag, NEWS_ID)
                    }
                }
            }
    }

    private fun tag(session: ServerSession, channel: String, chatId: String) =
        "${session.server.id}/$channel/$chatId"

    // Checked just before, but the check does not see through the function.
    @SuppressLint("MissingPermission")
    private fun show(news: News, session: ServerSession) {
        if (app.isVisible) return
        if (news.kind == News.Kind.Finished && !model.saved.tellsFinished) return
        val isAllowed = ContextCompat.checkSelfPermission(app, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED || Build.VERSION.SDK_INT < 33
        if (!isAllowed) return
        val channel = if (news.kind == News.Kind.Finished) FINISHED else NEEDS_YOU
        val open = Intent(app, MainActivity::class.java).apply {
            // Makes each one different, because Android compares nothing else that changes.
            data = "skipper-open:${session.server.id}/${news.chatId.orEmpty()}".toUri()
            putExtra(EXTRA_SERVER, session.server.id)
            putExtra(EXTRA_CHAT, news.chatId)
        }
        val notification = NotificationCompat.Builder(app, channel)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle(news.title)
            .setContentText(news.text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(news.text))
            // A command can say more than a stranger should read on a locked phone.
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setAutoCancel(true)
            .setContentIntent(
                PendingIntent.getActivity(
                    app, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .apply { if (model.sessions.size > 1) setSubText(session.server.name) }
            .build()
        manager.notify(tag(session, channel, news.chatId.orEmpty()), NEWS_ID, notification)
    }

    /** The one that Android wants for as long as the app stays connected. */
    fun connection(): Notification {
        val open = PendingIntent.getActivity(
            app, 0, Intent(app, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        return NotificationCompat.Builder(app, CONNECTION)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle("Listening for your agents")
            .setOngoing(true)
            .setSilent(true)
            .setContentIntent(open)
            .build()
    }

    /** The user is looking at everything now. */
    fun clear() {
        for (shown in manager.activeNotifications) if (shown.id == NEWS_ID) manager.cancel(shown.tag, NEWS_ID)
    }

    companion object {
        const val CONNECTION_ID = 1
        private const val NEWS_ID = 2
        private const val NEEDS_YOU = "needs-you"
        private const val FINISHED = "finished"
        private const val CONNECTION = "connection"
        const val EXTRA_SERVER = "server"
        const val EXTRA_CHAT = "chat"
    }
}
