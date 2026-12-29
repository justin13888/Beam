package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.PlaybackRepository
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ContinueWatchingEntry
import uniffi.beam_client_core.DeviceProfile
import uniffi.beam_client_core.HistoryEntry
import uniffi.beam_client_core.HistoryPage
import uniffi.beam_client_core.MediaGrant
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.PlaybackHttpConfig
import uniffi.beam_client_core.PlaybackPart
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.ProgressDrain
import uniffi.beam_client_core.ProgressOutcome
import uniffi.beam_client_core.QualityPolicy
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection
import uniffi.beam_client_core.startPositionSecs
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Playing the demo's clips, and what that leaves behind.
 *
 * A clip is addressed as a resource of this package, so the player opens it
 * with no session, no headers and no server.
 */
@Singleton
internal class DemoPlaybackRepository
    @Inject
    constructor(
        private val worlds: DemoWorlds,
    ) : PlaybackRepository {
        /** Nothing to do: every device Beam runs on decodes the clips. */
        override suspend fun setDeviceProfile(profile: DeviceProfile) = Unit

        override suspend fun sources(mediaId: String): List<MediaSourceView> {
            val world = worlds.world
            return listOf(world.catalog.source(world.playable(mediaId).file))
        }

        override suspend fun selectSource(
            mediaId: String,
            policy: QualityPolicy,
            linkBps: ULong?,
        ): SourceSelection =
            SourceSelection(
                source = sources(mediaId).single(),
                playability = Playability.Hardware,
                audioTrackIndex = 0u,
                reason =
                    when (policy) {
                        is QualityPolicy.Highest -> SelectionReason.Highest
                        is QualityPolicy.MatchScreen -> SelectionReason.BestForScreen
                        is QualityPolicy.Smallest -> SelectionReason.Smallest
                        is QualityPolicy.Specific -> SelectionReason.Chosen
                    },
                rejected = emptyList(),
            )

        /** The clips are on this device: there is no link to measure. */
        override suspend fun linkSpeed(
            network: String,
            mayMeasure: Boolean,
        ): ULong? = null

        override suspend fun linkSpeedWhilePlaying(network: String): ULong? = null

        override suspend fun isServerReachable(): Boolean = true

        /** Each title has one file, so there is nothing smaller to fall back to. */
        override suspend fun downgradeSource(
            titleId: String,
            currentFileId: String,
        ): SourceSelection? = null

        override suspend fun playbackConfig(fileId: String): PlaybackHttpConfig {
            val world = worlds.world
            return PlaybackHttpConfig(
                url = world.catalog.clipUrl(world.file(fileId)),
                headers = emptyMap(),
                trustedFingerprints = emptyList(),
                pinnedHost = "",
            )
        }

        override suspend fun playbackPlan(
            titleId: String?,
            fileId: String,
        ): PlaybackPlan {
            val world = worlds.world
            val file = world.file(fileId)
            return PlaybackPlan(
                parts =
                    listOf(
                        PlaybackPart(
                            fileId = file.id,
                            url = world.catalog.clipUrl(file),
                            durationSecs = file.clip.durationSecs,
                            sidecarSubtitles = emptyList(),
                        ),
                    ),
                startPartIndex = 0u,
                headers = emptyMap(),
                trustedFingerprints = emptyList(),
                pinnedHost = "",
                baseUrl = "",
            )
        }

        /** Nothing in the demo is downloaded. */
        override suspend fun downloadedPlaybackPlan(fileId: String): PlaybackPlan? = null

        override suspend fun probeActiveServer() = Unit

        override suspend fun markWatched(id: String) = worlds.world.mark(id, isWatched = true)

        override suspend fun markUnwatched(id: String) = worlds.world.mark(id, isWatched = false)

        override suspend fun continueWatching(limit: UInt?): List<ContinueWatchingEntry> {
            val world = worlds.world
            val rows = world.titles.mapNotNull(world::toContinue).sortedByDescending { it.updatedAtUnix }
            return limit?.let { rows.take(it.toInt()) } ?: rows
        }

        override suspend fun history(
            first: UInt?,
            after: String?,
        ): HistoryPage {
            val world = worlds.world
            val rows = world.titles.flatMap(world::historyOf).sortedByDescending { it.updatedAtUnix }
            val page = rows.demoPage(first, after)
            return HistoryPage(page.items, rows.size.toULong(), page.endCursor, page.hasNextPage)
        }

        override suspend fun reportProgress(
            fileId: String,
            positionSecs: Double,
            durationSecs: Double?,
            force: Boolean,
        ): ProgressOutcome {
            worlds.world.report(fileId, positionSecs)
            return ProgressOutcome.Sent(positionSecs)
        }

        /** Nothing is ever queued: every position is recorded as it is reported. */
        override suspend fun drainProgress(): ProgressDrain =
            ProgressDrain(sent = 0u, pending = 0u, retryInSecs = null, expiredServerIds = emptyList())

        override fun progressRetryDelaySecs(attempt: UInt): ULong =
            uniffi.beam_client_core.progressRetryDelaySecs(attempt)

        override suspend fun localStartPositionSecs(fileId: String): Double {
            val world = worlds.world
            val playable = world.titles.flatMap { it.playables }.firstOrNull { it.file.id == fileId } ?: return 0.0
            return startPositionSecs(world.resumePositionSecs(playable), playable.file.clip.durationSecs)
        }

        /** The clips are in this package, where nothing else can reach them. */
        override suspend fun mediaGrant(fileId: String): MediaGrant =
            throw BeamException.NotFound("The demo's clips are only on this device", "about:blank")
    }

/** [title]'s row in continue watching: what was last played of it, or the episode after one that was finished. */
private fun DemoWorld.toContinue(title: DemoTitle): ContinueWatchingEntry? {
    val (last, play) =
        title.playables
            .mapNotNull { playable -> playOf(playable)?.let { playable to it } }
            .maxByOrNull { (_, play) -> play.updatedAtUnix }
            ?: return null
    val next = if (play.completed) title.episodeAfter(last.id)?.takeUnless { isWatched(it.playable) } else null
    if (play.completed && next == null) return null
    if (!play.completed && play.positionSecs <= 0.0) return null
    val episode = next ?: title.episodes.firstOrNull { it.playable === last }
    val file = (next?.playable ?: last).file
    return ContinueWatchingEntry(
        mediaId = title.id,
        episodeId = episode?.playable?.id,
        fileId = file.id,
        kind = title.kind,
        positionSecs = if (next == null) play.positionSecs else 0.0,
        durationSecs = file.clip.durationSecs,
        progressFraction = if (next == null) play.fraction else 0.0,
        updatedAtUnix = play.updatedAtUnix,
        media = summary(title),
        episode = episode?.let { summary(it) },
        isNextUp = next != null,
    )
}

private fun DemoWorld.historyOf(title: DemoTitle): List<HistoryEntry> =
    title.playables.mapNotNull { playable ->
        val play = playOf(playable) ?: return@mapNotNull null
        val episode = title.episodes.firstOrNull { it.playable === playable }
        HistoryEntry(
            mediaId = title.id,
            episodeId = episode?.playable?.id,
            fileId = playable.file.id,
            kind = title.kind,
            positionSecs = play.positionSecs,
            durationSecs = play.durationSecs,
            progressFraction = play.fraction,
            completed = play.completed,
            updatedAtUnix = play.updatedAtUnix,
            media = summary(title),
            episode = episode?.let { summary(it) },
        )
    }
