package dev.beam.android.feature.player

import androidx.annotation.StringRes
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.model.SkipChoice
import dev.beam.android.core.model.SkipPreferences
import uniffi.beam_client_core.SkipMode
import uniffi.beam_client_core.SkipModes
import uniffi.beam_client_core.SkipMonitor
import uniffi.beam_client_core.SkipOffer

/**
 * Whether the skip on offer leads out of this episode and into the next: it
 * runs to the end, and there is a next one to play.
 */
internal fun PlayerScreenState.skipPlaysNext(): Boolean =
    skip?.reachesEnd == true && !playback.hasLaterPart && upNext?.fileId != null

/** What the skip button says; null while there is nothing to skip. */
@StringRes
internal fun PlayerScreenState.skipLabel(): Int? =
    skip?.let { if (skipPlaysNext()) R.string.player_next_episode else it.kind.skipLabel() }

/**
 * Tells the core's [SkipMonitor] where playback is, and how it got there.
 *
 * A seek can come from the notification or a headset as well as from this
 * screen, so it is told from the positions themselves: playback moves forward
 * a little at a time, and nothing else does.
 */
internal class SkipFollower {
    private val monitor = SkipMonitor()
    private var fileId: String? = null
    private var lastMs = 0L

    fun setChoices(skips: SkipPreferences) {
        val (recap, intro, credits, preview) = skips
        monitor.setModes(SkipModes(recap.mode(), intro.mode(), credits.mode(), preview.mode()))
    }

    /** The skip to offer, or to make, where [playback] now is. */
    fun offer(playback: PlaybackUiState): SkipOffer? {
        val part = playback.part
        if (part == null || playback.hasEnded || playback.error != null) return null
        if (part.fileId != fileId) {
            fileId = part.fileId
            // From its start: a file that opens on its titles was not sought to.
            lastMs = 0L
            monitor.load(part.markers)
        }
        val movedMs = playback.positionMs - lastMs
        lastMs = playback.positionMs
        return monitor.offer(
            positionMs = playback.positionMs,
            durationMs = playback.durationMs.takeIf { it > 0L },
            isSeek = movedMs !in PLAYED_MS,
        )
    }

    private fun SkipChoice.mode(): SkipMode =
        when (this) {
            SkipChoice.Button -> SkipMode.BUTTON
            SkipChoice.Automatic -> SkipMode.AUTOMATIC
            SkipChoice.Nothing -> SkipMode.OFF
        }

    private companion object {
        /** How far playback moves between two looks at it, at twice the speed and on a busy device. */
        val PLAYED_MS = -1_000L..5_000L
    }
}
