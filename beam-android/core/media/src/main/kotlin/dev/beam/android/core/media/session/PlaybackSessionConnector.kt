// Media3 marks most of its session surface @UnstableApi: the library
// guarantees behaviour, not source compatibility across minor versions. The
// protection is the pinned version in the catalog.
@file:UnstableApi

package dev.beam.android.core.media.session

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/** Brings the media session up for playback, and takes it down when the player closes. */
internal interface PlaybackSessionConnector {
    /** Publish the session, unless it already is. */
    fun open()

    /** Take the session and its notification away. */
    fun close()
}

/**
 * [PlaybackSessionConnector] over [PlaybackService].
 *
 * A [MediaController] of the app's own is what starts the service: connecting
 * binds it, and the service then publishes its session and posts the
 * notification, moving itself to the foreground while something plays.
 * Nothing is played through the controller. The app drives the player
 * directly, and the session follows because it wraps the same player.
 *
 * Main thread only, like the player.
 */
internal class ServicePlaybackSessionConnector(
    private val context: Context,
) : PlaybackSessionConnector {
    private var controller: ListenableFuture<MediaController>? = null

    override fun open() {
        if (controller?.isConnectedOrConnecting() == true) return
        // One left from a service that has since gone away.
        releaseController()
        controller =
            MediaController
                .Builder(context, SessionToken(context, ComponentName(context, PlaybackService::class.java)))
                .buildAsync()
    }

    override fun close() {
        if (controller == null) return
        releaseController()
        // Media3 starts the service as well as binding it once it goes to the
        // foreground, and never stops it, so unbinding alone would leave the
        // session published over an empty player.
        context.stopService(Intent(context, PlaybackService::class.java))
    }

    private fun releaseController() {
        controller?.let(MediaController::releaseFuture)
        controller = null
    }

    private fun ListenableFuture<MediaController>.isConnectedOrConnecting(): Boolean =
        !isDone || runCatching { Futures.getDone(this).isConnected }.getOrDefault(false)
}
