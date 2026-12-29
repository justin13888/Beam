// Media3 marks most of its ExoPlayer, DataSource and offline surface
// @UnstableApi: the library guarantees behaviour, not source compatibility
// across minor versions. Opting in at the file level is what the library
// itself documents for application code; the protection is the pinned version
// in the catalog, and an upgrade is a deliberate change that recompiles here.
@file:UnstableApi

package dev.beam.android.core.media.session

import android.app.ActivityManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.media3.common.ForwardingPlayer
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import dagger.hilt.android.AndroidEntryPoint
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import javax.inject.Inject

/**
 * Keeps playback alive when the app is not in front.
 *
 * A [MediaSessionService] is what makes the lock-screen and notification
 * controls, Bluetooth and headset buttons, and Android Auto work -- none of
 * which a bare [ExoPlayer] provides. It also owns the foreground notification,
 * which is what stops the system killing playback the moment the activity goes
 * away.
 */
@AndroidEntryPoint
public class PlaybackService : MediaSessionService() {
    /**
     * Injected rather than constructed here so the player the service publishes
     * and the player the UI drives are the same instance. Two players would
     * mean the notification and the screen disagreeing about what is playing.
     */
    @Inject
    internal lateinit var playerProvider: PlayerProvider

    private var mediaSession: MediaSession? = null
    private val scope = MainScope()

    override fun onCreate() {
        super.onCreate()
        val isTelevision = packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
        val player = playerProvider.exoPlayer().let { if (isTelevision) TelevisionSessionPlayer(it) else it }
        val session = playbackSession(this, player, openAppIntent())
        mediaSession = session
        // While a television plays, the notification and the lock screen drive
        // it: the player on this device has nothing loaded.
        scope.launch {
            playerProvider.remotePlayer.collect { remote -> session.player = remote ?: player }
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = mediaSession

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Swiping the app away stops playback only when it is already paused.
        // Killing active playback on a swipe is the behaviour every media app
        // is asked to stop doing: the viewer dismissed the task, not the audio.
        val player = mediaSession?.player
        if (player == null || !player.playWhenReady || player.mediaItemCount == 0) {
            stopSelf()
        }
    }

    override fun onDestroy() {
        // The session only: the player is the app's one instance, which the
        // next title plays on long after this service is gone.
        scope.cancel()
        mediaSession?.release()
        mediaSession = null
        super.onDestroy()
    }

    private fun openAppIntent(): PendingIntent {
        val launch = packageManager.getLaunchIntentForPackage(packageName)
        return PendingIntent.getActivity(
            this,
            0,
            launch,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }
}

/**
 * The app's player as a television's session drives it: a control outside the
 * app cannot start playback while the app is not in front.
 *
 * Leaving the app on a television pauses, because a film cannot be watched
 * from another app. A play key pressed there still reaches the session, and
 * would play the film behind whatever is on screen. On a phone, playing on in
 * the background is what the session is for.
 *
 * Only the session goes through this; the player screen drives the player
 * itself.
 */
private class TelevisionSessionPlayer(
    player: Player,
) : ForwardingPlayer(player) {
    override fun play() {
        if (isAppInFront()) super.play()
    }

    override fun setPlayWhenReady(playWhenReady: Boolean) {
        if (!playWhenReady || isAppInFront()) super.setPlayWhenReady(playWhenReady)
    }

    private fun isAppInFront(): Boolean {
        val process = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(process)
        // A process that only runs a foreground service ranks below this.
        return process.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
    }
}

/** The session the service publishes; [openApp] is what tapping its notification does. */
internal fun playbackSession(
    context: Context,
    player: Player,
    openApp: PendingIntent,
): MediaSession =
    MediaSession
        .Builder(context, player)
        .setSessionActivity(openApp)
        .setCallback(TrustedControllersOnly)
        .build()

/**
 * Lets this app and the system control playback, and no other app.
 *
 * The service has to be exported for the system to find it, so any app can ask
 * to connect. Media3 calls a controller trusted when it runs as this app or as
 * the system, holds the system-only `MEDIA_CONTENT_CONTROL` or
 * `STATUS_BAR_SERVICE` permission, or is a notification listener the viewer
 * enabled: the media notification and lock screen, Bluetooth, Android Auto,
 * Assistant, a watch. Its default leaves an untrusted controller unable to
 * play or pause, but still connected and told what is playing; here it is
 * turned away.
 *
 * Headset buttons do not pass through here. They reach the session as key
 * events, which Media3 runs as the media notification's controller -- one of
 * this app's own. Android lets any app send a media key to whatever is
 * playing, so another app can still press play or pause that way, as it can
 * for every media app; it learns nothing of what is playing by doing so.
 */
private object TrustedControllersOnly : MediaSession.Callback {
    override fun onConnectAsync(
        session: MediaSession,
        controller: MediaSession.ControllerInfo,
    ): ListenableFuture<MediaSession.ConnectionResult> =
        Futures.immediateFuture(
            if (controller.isTrusted) {
                MediaSession.ConnectionResult.AcceptedResultBuilder(session, controller).build()
            } else {
                MediaSession.ConnectionResult.reject()
            },
        )
}

/** Hands out the one [ExoPlayer] the app owns. */
public interface PlayerProvider {
    /** The shared player instance. */
    public fun exoPlayer(): ExoPlayer

    /** The player of the television the viewer is connected to, while they are. */
    public val remotePlayer: Flow<Player?> get() = flowOf(null)
}
