// Media3's Cast surface is @UnstableApi, like the rest of it; the protection is
// the pinned version in the catalog.
@file:UnstableApi

package dev.beam.android.core.media.cast

import android.content.Context
import androidx.media3.cast.Cast
import androidx.media3.cast.RemoteCastPlayer
import androidx.media3.cast.SessionAvailabilityListener
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import dev.beam.android.core.media.R
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** A television the viewer has connected to. */
internal data class CastReceiver(
    /** Plays on the television whatever it is given. */
    val player: Player,
    /** What the viewer calls it. */
    val name: String,
)

/** The television the viewer has connected to, while they are. */
internal interface CastReceivers {
    /** The connected one, or null. */
    val connected: StateFlow<CastReceiver?>
}

/** For a device that is itself the television. */
internal object NoCastReceivers : CastReceivers {
    override val connected: StateFlow<CastReceiver?> = MutableStateFlow(null)
}

/**
 * [CastReceivers] over Google Cast.
 *
 * Choosing a television is Google's own dialog, behind the Cast button. On a
 * device without Google Play services nothing is ever connected and the button
 * does not draw itself.
 *
 * Main thread only, as the Cast framework is.
 */
internal class GoogleCastReceivers(
    private val context: Context,
) : CastReceivers,
    SessionAvailabilityListener {
    private val mutableConnected = MutableStateFlow<CastReceiver?>(null)
    override val connected: StateFlow<CastReceiver?> = mutableConnected

    private val cast = Cast.getSingletonInstance(context).apply { initialize() }
    private val player =
        RemoteCastPlayer.Builder(context).build().also { it.setSessionAvailabilityListener(this) }

    init {
        if (player.isCastSessionAvailable) onCastSessionAvailable()
    }

    override fun onCastSessionAvailable() {
        val name = cast.currentCastSession?.castDevice?.friendlyName
        mutableConnected.value = CastReceiver(player, name ?: context.getString(R.string.media_cast_unnamed))
    }

    override fun onCastSessionUnavailable() {
        mutableConnected.value = null
    }
}

/** [there] on the television's player while one is connected, else [here]. */
internal inline fun CastReceiver?.driving(
    here: () -> Unit,
    there: (Player) -> Unit,
) {
    if (this == null) here() else there(player)
}

internal fun Player.empty() {
    stop()
    clearMediaItems()
}
