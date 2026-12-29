package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.TelemetryRepository
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.CollectionDetail
import uniffi.beam_client_core.CollectionPage
import uniffi.beam_client_core.ContinueWatchingEntry
import uniffi.beam_client_core.DeviceProfile
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.HistoryPage
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaGrant
import uniffi.beam_client_core.MediaLanguages
import uniffi.beam_client_core.MediaPage
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.PersonDetail
import uniffi.beam_client_core.PersonPage
import uniffi.beam_client_core.PlaybackHttpConfig
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.ProgressDrain
import uniffi.beam_client_core.ProgressOutcome
import uniffi.beam_client_core.QualityPolicy
import uniffi.beam_client_core.SourceSelection
import uniffi.beam_client_core.StartFailureCause
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.TelemetryClientKind
import uniffi.beam_client_core.TelemetryFlush
import javax.inject.Inject
import javax.inject.Singleton

/** The demo's catalog while it is on, and the active server's otherwise. */
@Singleton
internal class SwitchedCatalogRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: CatalogRepository,
        private val demo: DemoCatalogRepository,
    ) : CatalogRepository {
        private val shown: CatalogRepository get() = if (mode.isActive.value) demo else real

        override suspend fun browse(query: BrowseQuery): MediaPage = shown.browse(query)

        override suspend fun detail(mediaId: String): MediaDetail = shown.detail(mediaId)

        override suspend fun collections(
            first: UInt,
            after: String?,
        ): CollectionPage = shown.collections(first, after)

        override suspend fun collection(collectionId: String): CollectionDetail = shown.collection(collectionId)

        override suspend fun people(
            query: String?,
            first: UInt,
            after: String?,
        ): PersonPage = shown.people(query, first, after)

        override suspend fun person(personId: String): PersonDetail = shown.person(personId)

        override suspend fun genres(): List<String> = shown.genres()

        override suspend fun languages(libraryId: String?): MediaLanguages = shown.languages(libraryId)

        override suspend fun libraries(): List<LibrarySummary> = shown.libraries()

        override suspend fun upNext(
            showId: String,
            currentEpisodeId: String,
        ): EpisodeSummary? = shown.upNext(showId, currentEpisodeId)
    }

/**
 * Playback in the demo while it is on, and from the active server otherwise.
 *
 * A call about one file goes to the side the file is on, whatever is shown by
 * then: closing the player reports a last position in the background, and one
 * from the demo must never reach a server, nor a server's be lost to the demo.
 * What the device can decode is the core's to know either way.
 */
@Singleton
internal class SwitchedPlaybackRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: PlaybackRepository,
        private val demo: DemoPlaybackRepository,
    ) : PlaybackRepository {
        private val shown: PlaybackRepository get() = if (mode.isActive.value) demo else real

        private fun sideOf(fileId: String): PlaybackRepository = if (fileId.isDemoId) demo else real

        override suspend fun setDeviceProfile(profile: DeviceProfile) = real.setDeviceProfile(profile)

        override suspend fun sources(mediaId: String): List<MediaSourceView> = shown.sources(mediaId)

        override suspend fun selectSource(
            mediaId: String,
            policy: QualityPolicy,
            linkBps: ULong?,
        ): SourceSelection = shown.selectSource(mediaId, policy, linkBps)

        override suspend fun linkSpeed(
            network: String,
            mayMeasure: Boolean,
        ): ULong? = shown.linkSpeed(network, mayMeasure)

        override suspend fun linkSpeedWhilePlaying(network: String): ULong? = shown.linkSpeedWhilePlaying(network)

        override suspend fun isServerReachable(): Boolean = shown.isServerReachable()

        override suspend fun downgradeSource(
            titleId: String,
            currentFileId: String,
        ): SourceSelection? = shown.downgradeSource(titleId, currentFileId)

        override suspend fun playbackConfig(fileId: String): PlaybackHttpConfig = sideOf(fileId).playbackConfig(fileId)

        override suspend fun playbackPlan(
            titleId: String?,
            fileId: String,
        ): PlaybackPlan = sideOf(fileId).playbackPlan(titleId, fileId)

        override suspend fun downloadedPlaybackPlan(fileId: String): PlaybackPlan? =
            sideOf(fileId).downloadedPlaybackPlan(fileId)

        override suspend fun probeActiveServer() = shown.probeActiveServer()

        override suspend fun markWatched(id: String) = shown.markWatched(id)

        override suspend fun markUnwatched(id: String) = shown.markUnwatched(id)

        override suspend fun continueWatching(limit: UInt?): List<ContinueWatchingEntry> = shown.continueWatching(limit)

        override suspend fun history(
            first: UInt?,
            after: String?,
        ): HistoryPage = shown.history(first, after)

        override suspend fun reportProgress(
            fileId: String,
            positionSecs: Double,
            durationSecs: Double?,
            force: Boolean,
        ): ProgressOutcome = sideOf(fileId).reportProgress(fileId, positionSecs, durationSecs, force)

        override suspend fun drainProgress(): ProgressDrain = shown.drainProgress()

        override fun progressRetryDelaySecs(attempt: UInt): ULong = real.progressRetryDelaySecs(attempt)

        override suspend fun localStartPositionSecs(fileId: String): Double =
            sideOf(fileId).localStartPositionSecs(fileId)

        override suspend fun mediaGrant(fileId: String): MediaGrant = sideOf(fileId).mediaGrant(fileId)
    }

/**
 * Telemetry about the viewer's own servers only: what happens to a file of the
 * demo is recorded nowhere, and nothing is sent while the demo is on.
 */
@Singleton
internal class SwitchedTelemetryRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: TelemetryRepository,
    ) : TelemetryRepository {
        override fun setClientKind(kind: TelemetryClientKind) = real.setClientKind(kind)

        override fun recordStart(
            fileId: String,
            audioTrackIndex: UInt?,
        ): UInt = if (fileId.isDemoId) 0u else real.recordStart(fileId, audioTrackIndex)

        override fun recordStartFailure(
            fileId: String,
            cause: StartFailureCause,
            audioTrackIndex: UInt?,
        ): UInt = if (fileId.isDemoId) 0u else real.recordStartFailure(fileId, cause, audioTrackIndex)

        override fun recordRebuffer(
            fileId: String,
            durationMs: ULong,
        ): UInt = if (fileId.isDemoId) 0u else real.recordRebuffer(fileId, durationMs)

        override fun recordSourceSwitch(
            fromFileId: String,
            toFileId: String,
            trigger: SwitchTrigger,
        ): UInt = if (fromFileId.isDemoId) 0u else real.recordSourceSwitch(fromFileId, toFileId, trigger)

        override suspend fun flush(): TelemetryFlush =
            if (mode.isActive.value) {
                TelemetryFlush(sent = 0u, dropped = 0u, pending = 0u, disabled = false)
            } else {
                real.flush()
            }
    }
