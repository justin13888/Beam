package dev.beam.android.feature.player

import dev.beam.android.core.ffi.asPolicy
import dev.beam.android.core.ffi.network.NetworkAvailability
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.media.player.BeamPlayer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.PreloadFacts
import uniffi.beam_client_core.PreloadStep
import uniffi.beam_client_core.preloadStep

/**
 * Gets the episode after this one ready while this one ends: which version of
 * it to play, and then its first bytes. When to is the core's rule.
 *
 * Nothing is reported for it: it was not played.
 */
internal class NextEpisode(
    private val scope: CoroutineScope,
    private val player: BeamPlayer,
    private val playback: PlaybackRepository,
    private val preferences: PreferencesRepository,
    private val network: NetworkAvailability,
) {
    private var episode: EpisodeSummary? = null
    private var version: Deferred<String>? = null
    private var reading: Job? = null

    /** Make [next] as ready as the core says it should be by now. */
    fun follow(
        next: EpisodeSummary?,
        facts: PreloadFacts,
    ) {
        val step = if (next?.fileId == null) PreloadStep.NOTHING else preloadStep(facts)
        if (next == null || step == PreloadStep.NOTHING) return drop()
        if (next.id != episode?.id) drop()
        episode = next
        val version = version ?: scope.async { choose(next) }.also { version = it }
        if (step == PreloadStep.READ_OPENING && reading == null) {
            reading = scope.launch { player.readOpening(next.id, version.await()) }
        }
    }

    /**
     * The version of [next] to play now: the one chosen, or one chosen here.
     * It is no longer this one's to drop.
     */
    suspend fun take(next: EpisodeSummary): String {
        val chosen = version.takeIf { episode?.id == next.id }
        version = null
        // What it has read stays; the player reads the rest itself.
        drop()
        return chosen?.await() ?: choose(next)
    }

    /** It is not wanted, or not now. */
    fun drop() {
        version?.cancel()
        reading?.cancel()
        episode = null
        version = null
        reading = null
    }

    /**
     * By the viewer's stated quality and the link's speed where it was
     * measured before: doing so now it would take from the film playing. The server's
     * own choice stands in where the versions cannot be listed in time, and
     * where it is on this device already.
     */
    private suspend fun choose(next: EpisodeSummary): String {
        val fallback = requireNotNull(next.fileId) { "an episode with no file is never next" }
        if (player.isOnDevice(fallback)) return fallback
        return withTimeoutOrNull(CHOOSE_TIMEOUT_MS) {
            try {
                val linkBps = network.network.first()?.let { playback.linkSpeedWhilePlaying(it.id) }
                val policy =
                    preferences.preferences
                        .first()
                        .quality
                        .asPolicy()
                playback.selectSource(next.id, policy, linkBps).source.fileId
            } catch (_: BeamException) {
                null
            }
        } ?: fallback
    }

    private companion object {
        /** As long as the core gives a plan's own lookup before it plays without one. */
        const val CHOOSE_TIMEOUT_MS = 3_000L
    }
}

/** What the core's rule asks about the episode playing. */
internal fun PlayerScreenState.preloadFacts(
    isNextDismissed: Boolean,
    isMetered: Boolean,
): PreloadFacts =
    PreloadFacts(
        positionMs = playback.positionMs.coerceAtLeast(0L).toULong(),
        durationMs = playback.durationMs.coerceAtLeast(0L).toULong(),
        bufferedToMs = playback.bufferedPositionMs.coerceAtLeast(0L).toULong(),
        // Another part of the same film comes first, and a television fetches for itself.
        autoplaysNext = autoPlayNext && !isNextDismissed && !playback.hasLaterPart && playback.castingTo == null,
        isMetered = isMetered,
        isStruggling = playback.isStruggling || playback.error != null,
    )
