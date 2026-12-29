package dev.beam.android.core.testing

import dev.beam.android.core.ffi.repository.PlaybackRepository
import kotlinx.coroutines.CompletableDeferred
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ContinueWatchingEntry
import uniffi.beam_client_core.DeviceProfile
import uniffi.beam_client_core.HistoryPage
import uniffi.beam_client_core.MediaGrant
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.PlaybackHttpConfig
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.ProgressDrain
import uniffi.beam_client_core.ProgressOutcome
import uniffi.beam_client_core.QualityPolicy
import uniffi.beam_client_core.SourceSelection

/** A playback surface that records what it was told. */
public class FakePlaybackRepository : PlaybackRepository {
    /** Set to make every call throw. */
    public var failWith: BeamException? = null

    /** The profile last handed to [setDeviceProfile]. */
    public var deviceProfile: DeviceProfile? = null

    /** Sources returned by [sources]. */
    public var sourceList: List<MediaSourceView> = listOf(Fixtures.source())

    /** The selection returned by [selectSource]. */
    public var selection: SourceSelection? = null

    /** Rows returned by [continueWatching]. */
    public var continueWatchingRows: List<ContinueWatchingEntry> =
        listOf(Fixtures.continueWatching())

    /** The page returned by [history]. */
    public var historyPage: HistoryPage =
        HistoryPage(listOf(Fixtures.historyEntry()), 1uL, endCursor = "c1", hasNextPage = false)

    /** The `after` cursor of every [history] request, in order. */
    public val historyAfters: MutableList<String?> = mutableListOf()

    /**
     * When set, [history] holds its answer until this completes.
     *
     * The page and the hold are both read when the request is made, so a test
     * can hold one request open, then set up what the next one answers.
     */
    public var historyHold: CompletableDeferred<Unit>? = null

    /**
     * Every progress report, in order.
     *
     * Records the duration and the force flag as well as the position, because
     * the interesting assertions are about *those*: whether a pause forced a
     * send, and whether an unknown duration was sent as absent rather than as
     * a confident zero.
     */
    public val reportedProgress: MutableList<ProgressReport> = mutableListOf()

    /** What [reportProgress] returns. */
    public var progressOutcome: ProgressOutcome = ProgressOutcome.Sent(0.0)

    /** How many positions are queued; [drainProgress] sends them all. */
    public var pending: UInt = 0u

    /** How many times [drainProgress] was called. */
    public var drainCalls: Int = 0

    /** Set while the server is unreachable: [drainProgress] sends nothing and keeps [pending]. */
    public var serverDown: Boolean = false

    /** The wait [drainProgress] names while [serverDown] leaves something queued. */
    public var retryInSecs: ULong = 2uL

    /** The wait [progressRetryDelaySecs] names after a drain threw. */
    public var failedDrainRetrySecs: ULong = 2uL

    /** Every attempt number [progressRetryDelaySecs] was asked about, in order. */
    public val failedDrainAttempts: MutableList<UInt> = mutableListOf()

    override suspend fun setDeviceProfile(profile: DeviceProfile) {
        deviceProfile = profile
    }

    /** Every title [sources] was asked about, in order. */
    public val sourceRequests: MutableList<String> = mutableListOf()

    override suspend fun sources(mediaId: String): List<MediaSourceView> {
        sourceRequests += mediaId
        failWith?.let { throw it }
        return sourceList
    }

    /** The policy [selectSource] was last asked for. */
    public var selectionPolicy: QualityPolicy? = null
        private set

    /** Every `(title, link speed)` [selectSource] was asked for, in order. */
    public val selectionRequests: MutableList<Pair<String, ULong?>> = mutableListOf()

    /** What [selectSource] answers where the link's speed is known; [selection] otherwise. */
    public var measuredSelection: SourceSelection? = null

    override suspend fun selectSource(
        mediaId: String,
        policy: QualityPolicy,
        linkBps: ULong?,
    ): SourceSelection {
        selectionPolicy = policy
        selectionRequests += mediaId to linkBps
        failWith?.let { throw it }
        if (linkBps != null) measuredSelection?.let { return it }
        return selection ?: throw BeamException.NotFound("This title has no playable files", "about:blank")
    }

    /** The speed of each network's link, once measured. */
    public val linkSpeeds: MutableMap<String, ULong> = mutableMapOf()

    /** What measuring a link finds; null where it finds nothing. */
    public var measuredBps: ULong? = null

    /** Every network measured, in order. */
    public val measurements: MutableList<String> = mutableListOf()

    /** When set, a measurement holds its answer until this completes. */
    public var measureHold: CompletableDeferred<Unit>? = null

    override suspend fun linkSpeed(
        network: String,
        mayMeasure: Boolean,
    ): ULong? {
        linkSpeeds[network]?.let { return it }
        if (!mayMeasure) return null
        measurements += network
        measureHold?.await()
        return measuredBps?.also { linkSpeeds[network] = it }
    }

    override suspend fun isServerReachable(): Boolean = unreachableBecause == null

    /** The fallback returned by [downgradeSource]; null means nothing smaller plays. */
    public var downgrade: SourceSelection? = null

    /** Every `(titleId, currentFileId)` [downgradeSource] was asked for, in order. */
    public val downgradeRequests: MutableList<Pair<String, String>> = mutableListOf()

    /** When set, [downgradeSource] holds its answer until this completes. */
    public var downgradeHold: CompletableDeferred<Unit>? = null

    override suspend fun downgradeSource(
        titleId: String,
        currentFileId: String,
    ): SourceSelection? {
        downgradeRequests += titleId to currentFileId
        downgradeHold?.await()
        failWith?.let { throw it }
        return downgrade
    }

    override suspend fun playbackConfig(fileId: String): PlaybackHttpConfig {
        failWith?.let { throw it }
        return PlaybackHttpConfig(
            url = "https://beam.test/v1/files/$fileId/stream",
            headers = mapOf("Cookie" to "beam_session=test"),
            trustedFingerprints = emptyList(),
            pinnedHost = "beam.test",
        )
    }

    /** Plans [playbackPlan] answers, keyed by the file asked for; any other file is planned alone. */
    public val plans: MutableMap<String, PlaybackPlan> = mutableMapOf()

    /** Every `(titleId, fileId)` [playbackPlan] was asked for, in order. */
    public val planRequests: MutableList<Pair<String?, String>> = mutableListOf()

    /** When set, [playbackPlan] holds its answer until this completes. */
    public var planHold: CompletableDeferred<Unit>? = null

    override suspend fun playbackPlan(
        titleId: String?,
        fileId: String,
    ): PlaybackPlan {
        planRequests += titleId to fileId
        planHold?.await()
        failWith?.let { throw it }
        return plans[fileId] ?: Fixtures.plan(listOf(Fixtures.part(fileId)))
    }

    /**
     * Plans [downloadedPlaybackPlan] answers, keyed by the file asked for. Not
     * subject to [failWith]: they are read with no session and no server.
     */
    public val downloadedPlans: MutableMap<String, PlaybackPlan> = mutableMapOf()

    override suspend fun downloadedPlaybackPlan(fileId: String): PlaybackPlan? = downloadedPlans[fileId]

    /** What stands between the app and the server, thrown by [probeActiveServer]; null while it answers. */
    public var unreachableBecause: BeamException? = null

    override suspend fun probeActiveServer() {
        unreachableBecause?.let { throw it }
    }

    /**
     * The ids the viewer has marked watched and not since unmarked.
     *
     * A set rather than a call log, so marking then unmarking reads back as
     * unwatched -- what the server would answer.
     */
    public val watched: MutableSet<String> = mutableSetOf()

    override suspend fun markWatched(id: String) {
        failWith?.let { throw it }
        watched += id
    }

    override suspend fun markUnwatched(id: String) {
        failWith?.let { throw it }
        watched -= id
    }

    /** The `limit` of every [continueWatching] request, in order. */
    public val continueWatchingLimits: MutableList<UInt?> = mutableListOf()

    override suspend fun continueWatching(limit: UInt?): List<ContinueWatchingEntry> {
        continueWatchingLimits += limit
        failWith?.let { throw it }
        return continueWatchingRows
    }

    override suspend fun history(
        first: UInt?,
        after: String?,
    ): HistoryPage {
        historyAfters += after
        val page = historyPage
        historyHold?.await()
        failWith?.let { throw it }
        return page
    }

    override suspend fun reportProgress(
        fileId: String,
        positionSecs: Double,
        durationSecs: Double?,
        force: Boolean,
    ): ProgressOutcome {
        reportedProgress += ProgressReport(fileId, positionSecs, durationSecs, force)
        failWith?.let { throw it }
        return progressOutcome
    }

    override suspend fun drainProgress(): ProgressDrain {
        drainCalls += 1
        failWith?.let { throw it }
        // The core does not throw for an unreachable server: it stops at the
        // first failed send, backs that entry off and names when it is due.
        if (serverDown) {
            return ProgressDrain(
                sent = 0u,
                pending = pending,
                retryInSecs = retryInSecs.takeIf { pending > 0u },
                expiredServerIds = emptyList(),
            )
        }
        val sent = pending
        pending = 0u
        return ProgressDrain(sent = sent, pending = 0u, retryInSecs = null, expiredServerIds = emptyList())
    }

    override fun progressRetryDelaySecs(attempt: UInt): ULong {
        failedDrainAttempts += attempt
        return failedDrainRetrySecs
    }

    /**
     * What [localStartPositionSecs] answers per file: where the core's start
     * rule puts the position this device recorded. A file absent here was
     * never recorded, and starts at 0.
     */
    public val localStartPositions: MutableMap<String, Double> = mutableMapOf()

    /** Set to make [localStartPositionSecs] throw, as a record that cannot be read does. */
    public var localStartFailure: BeamException? = null

    override suspend fun localStartPositionSecs(fileId: String): Double {
        localStartFailure?.let { throw it }
        return localStartPositions[fileId] ?: 0.0
    }

    /** Every file [mediaGrant] was asked for a link to, in order. */
    public val grantRequests: MutableList<String> = mutableListOf()

    /** When each grant [mediaGrant] answers expires. */
    public var grantExpiresAtUnix: Long = 14_400L

    /** Set to make [mediaGrant] alone throw. */
    public var grantFailure: BeamException? = null

    /** Each grant is numbered, as the server never answers the same one twice. */
    override suspend fun mediaGrant(fileId: String): MediaGrant {
        grantRequests += fileId
        (failWith ?: grantFailure)?.let { throw it }
        val grant = "grant-${grantRequests.size}"
        return MediaGrant(
            streamUrl = "https://beam.test/v1/files/$fileId/stream?grant=$grant",
            downloadUrl = "https://beam.test/v1/files/$fileId/download?grant=$grant",
            expiresAtUnix = grantExpiresAtUnix,
        )
    }
}
