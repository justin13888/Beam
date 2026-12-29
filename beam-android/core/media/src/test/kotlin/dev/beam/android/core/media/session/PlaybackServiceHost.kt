@file:UnstableApi

package dev.beam.android.core.media.session

import android.app.Application
import android.app.Service
import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.IntentFilter
import android.content.ServiceConnection
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import dagger.hilt.android.components.ServiceComponent
import dagger.hilt.android.internal.builders.ServiceComponentBuilder
import dagger.hilt.android.internal.managers.ServiceComponentManager
import dagger.hilt.internal.GeneratedComponent
import dagger.hilt.internal.GeneratedComponentManager
import kotlinx.coroutines.flow.MutableStateFlow
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ServiceController

/**
 * The part of Android that runs a service, which Robolectric leaves out:
 * binding creates it, and it is destroyed once it is neither bound nor
 * started.
 */
internal class ServiceHost(
    private val application: Application,
) : ContextWrapper(application) {
    private var controller: ServiceController<PlaybackService>? = null
    private val bound = mutableSetOf<ServiceConnection>()

    val service: PlaybackService? get() = controller?.get()

    fun sessions(): List<MediaSession> = service?.sessions.orEmpty()

    fun notification() = service?.let { shadowOf(it).lastForegroundNotification }

    /** The viewer swipes the notification away. */
    fun dismissNotification() {
        val dismissal = checkNotNull(notification()).deleteIntent
        checkNotNull(service).onStartCommand(shadowOf(dismissal).savedIntent, 0, 1)
    }

    override fun getApplicationContext(): Context = this

    override fun bindService(
        service: Intent,
        conn: ServiceConnection,
        flags: Int,
    ): Boolean {
        val running =
            controller ?: Robolectric.buildService(PlaybackService::class.java).create().also { controller = it }
        bound += conn
        conn.onServiceConnected(ComponentName(application, PlaybackService::class.java), running.get().onBind(service))
        return true
    }

    override fun unbindService(conn: ServiceConnection) {
        bound -= conn
        destroyIfUnused()
    }

    override fun stopService(name: Intent): Boolean {
        shadowOf(application).clearStartedServices()
        destroyIfUnused()
        return true
    }

    /** The system destroys the service while the app is still bound to it. */
    fun kill() {
        shadowOf(application).clearStartedServices()
        val connections = bound.toList()
        bound.clear()
        destroyIfUnused()
        connections.forEach { it.onServiceDisconnected(ComponentName(application, PlaybackService::class.java)) }
    }

    private fun destroyIfUnused() {
        // Media3 starts the service through its own context as it goes to the
        // foreground, which is the application's record rather than this one's.
        if (bound.isNotEmpty() || shadowOf(application).peekNextStartedService() != null) return
        // Forgotten first: destroying the service disconnects the app's
        // controller, which unbinds in turn.
        val running = controller ?: return
        controller = null
        running.destroy()
    }
}

/**
 * The application the service is injected from, holding the one binding it
 * asks for. Hilt's own test application would need the module's whole graph,
 * and with it the native core.
 */
internal class PlaybackServiceApplication :
    Application(),
    GeneratedComponentManager<Any> {
    lateinit var player: ExoPlayer

    /** The player of the television the viewer is connected to. */
    val television = MutableStateFlow<Player?>(null)

    /** The activity the session's notification opens. */
    fun addLauncher() {
        val launcher = ComponentName(this, "dev.beam.android.MainActivity")
        shadowOf(packageManager).run {
            addActivityIfNotPresent(launcher)
            addIntentFilterForActivity(
                launcher,
                IntentFilter(Intent.ACTION_MAIN).apply { addCategory(Intent.CATEGORY_LAUNCHER) },
            )
        }
    }

    override fun generatedComponent(): Any = Component()

    private inner class Component :
        GeneratedComponent,
        ServiceComponentManager.ServiceComponentBuilderEntryPoint {
        override fun serviceComponentBuilder(): ServiceComponentBuilder =
            object : ServiceComponentBuilder {
                override fun service(service: Service): ServiceComponentBuilder = this

                override fun build(): ServiceComponent = PlayerInjector()
            }
    }

    private inner class PlayerInjector :
        ServiceComponent,
        PlaybackService_GeneratedInjector {
        override fun injectPlaybackService(playbackService: PlaybackService) {
            playbackService.playerProvider =
                object : PlayerProvider {
                    override fun exoPlayer(): ExoPlayer = player

                    override val remotePlayer = television
                }
        }
    }
}
