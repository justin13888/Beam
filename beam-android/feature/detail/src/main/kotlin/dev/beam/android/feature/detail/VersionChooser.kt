package dev.beam.android.feature.detail

import dev.beam.android.core.ffi.asPolicy
import dev.beam.android.core.ffi.network.NetworkAvailability
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import kotlinx.coroutines.flow.first
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.RejectedSource
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.SourceSelection

/**
 * Which version of a title Play starts: the viewer's stated quality, on this
 * device, over the link as far as its speed is known.
 */
internal class VersionChooser(
    private val mediaId: String,
    private val playback: PlaybackRepository,
    private val preferences: PreferencesRepository,
    private val network: NetworkAvailability,
) {
    /** The version by what is known already, which nothing has to be waited for to know. */
    suspend fun choose(sources: List<MediaSourceView>): SourceSelection? {
        val remembered =
            if (sources.size > 1) {
                network.network.first()?.let { playback.linkSpeed(it.id, mayMeasure = false) }
            } else {
                null
            }
        return select(remembered)
    }

    /**
     * The version by the link's speed, measured now where [chosen] was not
     * made by it; null where that is no better than [chosen]. A metered
     * connection is measured only once the viewer [isAllowed] it.
     */
    suspend fun chooseByLink(
        chosen: SourceSelection?,
        isAllowed: Boolean,
    ): SourceSelection? {
        if (!chosen.isOpenToLink()) return null
        val over = network.network.first() ?: return null
        if (over.isMetered && !isAllowed) return null
        return playback.linkSpeed(over.id, mayMeasure = true)?.let { select(it) }
    }

    /** Whether measuring could change [chosen], and is the viewer's to allow. */
    suspend fun offersMeasuring(chosen: SourceSelection?): Boolean =
        chosen.isOpenToLink() && network.network.first()?.isMetered == true

    private suspend fun select(linkBps: ULong?): SourceSelection? =
        try {
            val policy =
                preferences.preferences
                    .first()
                    .quality
                    .asPolicy()
            playback.selectSource(mediaId, policy, linkBps)
        } catch (_: BeamException) {
            null
        }

    /** Whether there is more than one version to choose from, and the link had no say. */
    private fun SourceSelection?.isOpenToLink(): Boolean =
        this != null && linkBps == null && rejected.any { it.plays() }
}

/**
 * Whether a version set aside plays here all the same, so that the viewer can
 * pick it.
 *
 * Keyed on the cause rather than on [uniffi.beam_client_core.RejectionReason.EXCLUDED_BY_POLICY]:
 * that reason also covers [RejectionCause.NoLongerAvailable], a file that is
 * gone and so cannot be played however it is picked.
 */
internal fun RejectedSource.plays(): Boolean =
    cause is RejectionCause.NotBestMatch || cause is RejectionCause.ExceedsLink
