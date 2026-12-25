package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.R
import org.json.JSONArray
import org.json.JSONObject
import uniffi.beam_client_core.AdminEvent
import uniffi.beam_client_core.AdminLogEntry
import uniffi.beam_client_core.AdminUser
import uniffi.beam_client_core.CountRange
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.EventCategory
import uniffi.beam_client_core.FailureRateRow
import uniffi.beam_client_core.FileSizeCount
import uniffi.beam_client_core.FileSizeRange
import uniffi.beam_client_core.LibraryReport
import uniffi.beam_client_core.LibraryTelemetryPreview
import uniffi.beam_client_core.LogLevel
import uniffi.beam_client_core.MediaEnrichment
import uniffi.beam_client_core.NamedCount
import uniffi.beam_client_core.PlaybackTelemetrySummary
import uniffi.beam_client_core.RebufferBucket
import uniffi.beam_client_core.RebufferBucketRow
import uniffi.beam_client_core.ScanJob
import uniffi.beam_client_core.ScanJobState
import uniffi.beam_client_core.SourceSwitchRow
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.TotalSizeRange
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneOffset

/** What an administrator sees and has changed in one visit to the demo. */
internal class DemoAdmin(
    val world: DemoWorld,
) {
    val version: String = world.resources.getString(R.string.demo_server_version)

    val uptimeSecs: ULong get() = (world.nowUnix() - world.daysAgo(UPTIME_DAYS)).toULong()

    val users =
        mutableListOf(
            user(DEMO_USER_ID, R.string.demo_user_name, isAdmin = true),
            user("${DEMO_ID_PREFIX}user-family", R.string.demo_user_family, isAdmin = false),
            user("${DEMO_ID_PREFIX}user-guest", R.string.demo_user_guest, isAdmin = false),
        )

    /** When each library was last asked to be scanned, by its id. */
    private val scans = mutableMapOf<String, Long>()

    /** Every scan's finish, newest first, including that of one still under way. */
    private val scanEvents: MutableList<AdminEvent> =
        world.libraries
            .map { scanEvent(it.id, it.name, world.daysAgo(1)) }
            .toMutableList()

    /** What has happened by now, newest first: a scan is reported once it has finished. */
    val events: List<AdminEvent>
        get() = world.nowUnix().let { now -> scanEvents.filter { it.timestampUnix <= now } }

    /** The title nothing was found for, so there is one to fix by hand. */
    private val unmatched = world.catalog.titles.first { it.id == "${DEMO_ID_PREFIX}sprite-fright" }

    private val enrichmentByTitle =
        world.catalog.titles
            .associate { it.id to enrichmentOf(it) }
            .toMutableMap()

    fun enrichments(): List<MediaEnrichment> = world.titles.map { enrichmentByTitle.getValue(it.id) }

    fun enrichment(mediaId: String): MediaEnrichment = enrichmentByTitle.getValue(world.title(mediaId).id)

    fun change(
        mediaId: String,
        transform: (MediaEnrichment) -> MediaEnrichment,
    ): MediaEnrichment =
        transform(enrichment(mediaId))
            .copy(updatedAtUnix = world.nowUnix())
            .also { enrichmentByTitle[mediaId] = it }

    /** What stands in for a metadata provider's identifier of [title]. */
    fun providerRef(title: DemoTitle): String = title.id

    /** Scans the library, unless a scan of it is already under way. */
    fun startScan(libraryId: String) {
        val library = world.libraries.firstOrNull { it.id == libraryId } ?: throw DemoWorld.missing(libraryId)
        if (scanJob(libraryId)?.state == ScanJobState.RUNNING) return
        val now = world.nowUnix()
        scans[libraryId] = now
        scanEvents.add(0, scanEvent(library.id, library.name, now + SCAN_SECS))
    }

    /** Runs for a few seconds after it was asked for, so the row shows a scan under way and then finished. */
    fun scanJob(libraryId: String): ScanJob? {
        val startedAt = scans[libraryId] ?: return null
        val files =
            world.titles
                .filter { it.libraryId == libraryId }
                .sumOf { it.playables.size }
                .toULong()
        val finishedAt = startedAt + SCAN_SECS
        val finished = world.nowUnix() >= finishedAt
        return ScanJob(
            id = "$libraryId/scan-$startedAt",
            libraryId = libraryId,
            state = if (finished) ScanJobState.SUCCEEDED else ScanJobState.RUNNING,
            totalCount = files,
            processedCount = if (finished) files else files / 2uL,
            addedCount = 0uL,
            changedCount = 0uL,
            failedCount = 0uL,
            missingCount = 0uL,
            finishedAtUnix = finishedAt.takeIf { finished },
            failure = null,
        )
    }

    /** The scans, the title that did not match, and the server's start, newest first. */
    fun logs(): List<AdminLogEntry> {
        val events = events
        return events.mapIndexed { index, event ->
            log("scan-${events.size - index}", event.level, "library_scan", event.message, event.timestampUnix)
        } +
            log(
                "unmatched",
                LogLevel.WARNING,
                "enrichment",
                world.resources.getString(R.string.demo_log_unmatched, unmatched.title),
                world.daysAgo(2),
            ) +
            log(
                "started",
                LogLevel.INFO,
                "system",
                world.resources.getString(R.string.demo_log_started),
                world.daysAgo(UPTIME_DAYS),
            )
    }

    fun playbackTelemetry(
        from: String?,
        to: String?,
    ): PlaybackTelemetrySummary {
        val today = LocalDate.ofInstant(Instant.ofEpochSecond(world.nowUnix()), ZoneOffset.UTC)
        val total = failureRate("", started = 48uL, failed = 2uL)
        return PlaybackTelemetrySummary(
            enabled = true,
            from = from ?: today.minusDays(DEFAULT_RANGE_DAYS - 1).toString(),
            to = to ?: today.toString(),
            retentionDays = 400u,
            started = total.started,
            failed = total.failed,
            rebuffers = 3uL,
            rebufferTotalMs = 5_200uL,
            sourceSwitches = 1uL,
            byVideoCodec = listOf(failureRate("h264", 40uL, 0uL), failureRate("hevc", 8uL, 2uL)),
            byAudioCodec = listOf(total.copy(label = "aac")),
            byClient = listOf(failureRate("android", 30uL, 1uL), failureRate("web", 18uL, 1uL)),
            rebufferHistogram =
                listOf(
                    RebufferBucketRow(RebufferBucket.UNDER1_SECS, 1uL),
                    RebufferBucketRow(RebufferBucket.FROM1_TO3_SECS, 2uL),
                    RebufferBucketRow(RebufferBucket.FROM3_TO10_SECS, 0uL),
                    RebufferBucketRow(RebufferBucket.FROM10_TO30_SECS, 0uL),
                    RebufferBucketRow(RebufferBucket.AT_LEAST30_SECS, 0uL),
                ),
            switches = listOf(SourceSwitchRow("android", SwitchTrigger.AUTO, "uhd", "fhd", 1uL)),
        )
    }

    /** The report a server would send, with nowhere to send it: the demo sends nothing. */
    fun libraryReport(): LibraryTelemetryPreview {
        val files = world.titles.flatMap { it.playables }
        val shows = world.titles.count { it.episodes.isNotEmpty() }
        val episodes = world.titles.sumOf { it.episodes.size }
        val report =
            LibraryReport(
                schemaVersion = 1u,
                serverVersion = version,
                generatedOn = Instant.ofEpochSecond(world.nowUnix()).toString().substringBefore('T'),
                libraries = few(world.libraries.size),
                movies = few(world.titles.size - shows),
                shows = few(shows),
                seasons = few(shows),
                episodes = few(episodes),
                movieFiles = few(files.size - episodes),
                episodeFiles = few(episodes),
                unclassifiedFiles = CountRange.NONE,
                containers = named("mp4", files.size),
                videoCodecs = named("h264", files.size),
                audioCodecs = named("aac", files.size),
                subtitleCodecs = emptyList(),
                fileSizes =
                    listOf(FileSizeCount(FileSizeRange.UNDER1_GIB, few(files.size))).filter { files.isNotEmpty() },
                totalSize = TotalSizeRange.UNDER100_GIB,
            )
        return LibraryTelemetryPreview(
            destinationConfigured = false,
            destinationOrigin = null,
            lastSentAtUnix = null,
            nextSendAtUnix = null,
            report = report,
            contentType = "application/json",
            payload = report.toJson().toString(),
        )
    }

    /** The range a count this small falls in: the demo has under ten of everything. */
    private fun few(count: Int): CountRange = if (count == 0) CountRange.NONE else CountRange.FROM1_TO9

    private fun named(
        name: String,
        count: Int,
    ): List<NamedCount> = if (count == 0) emptyList() else listOf(NamedCount(name, few(count)))

    private fun failureRate(
        label: String,
        started: ULong,
        failed: ULong,
    ) = FailureRateRow(label, started, failed, failed.toDouble() / (started + failed).toDouble())

    private fun user(
        id: String,
        name: Int,
        isAdmin: Boolean,
    ) = AdminUser(id, world.resources.getString(name), null, null, isAdmin, false, world.daysAgo(UPTIME_DAYS))

    private fun scanEvent(
        libraryId: String,
        name: String,
        atUnix: Long,
    ) = AdminEvent(
        id = "$libraryId/scanned-$atUnix",
        level = LogLevel.INFO,
        category = EventCategory.LIBRARY_SCAN,
        message = world.resources.getString(R.string.demo_log_scan_finished, name),
        libraryId = libraryId,
        libraryName = name,
        timestampUnix = atUnix,
    )

    private fun log(
        id: String,
        level: LogLevel,
        category: String,
        message: String,
        atUnix: Long,
    ) = AdminLogEntry(DEMO_ID_PREFIX + id, level, category, message, null, Instant.ofEpochSecond(atUnix).toString())

    private fun enrichmentOf(title: DemoTitle): MediaEnrichment {
        val isMatched = title !== unmatched
        return MediaEnrichment(
            mediaId = title.id,
            kind = title.kind,
            title = title.title,
            year = title.year,
            status = if (isMatched) EnrichmentStatus.ENRICHED else EnrichmentStatus.UNMATCHED,
            attemptCount = 1u,
            matchedRef = providerRef(title).takeIf { isMatched },
            matchConfidence = MATCH_CONFIDENCE.takeIf { isMatched },
            pinnedRef = null,
            pinSource = null,
            lockedFields = emptyList(),
            lastError = world.resources.getString(R.string.demo_enrichment_unmatched).takeUnless { isMatched },
            nextAttemptAtUnix = null,
            enrichedAtUnix = world.daysAgo(2).takeIf { isMatched },
            updatedAtUnix = world.daysAgo(2),
        )
    }

    private companion object {
        const val SCAN_SECS = 4L
        const val UPTIME_DAYS = 45L
        const val DEFAULT_RANGE_DAYS = 30L
        const val MATCH_CONFIDENCE = 0.98
    }
}

/** The report as JSON, under the names a server gives its fields and ranges. */
private fun LibraryReport.toJson(): JSONObject =
    JSONObject()
        .put("schema_version", schemaVersion.toInt())
        .put("server_version", serverVersion)
        .put("generated_on", generatedOn)
        .put("libraries", libraries.wireName())
        .put("titles", JSONObject().put("movies", movies.wireName()).put("shows", shows.wireName()))
        .put("seasons", seasons.wireName())
        .put("episodes", episodes.wireName())
        .put(
            "files",
            JSONObject()
                .put("movie", movieFiles.wireName())
                .put("episode", episodeFiles.wireName())
                .put("unclassified", unclassifiedFiles.wireName()),
        ).put("containers", containers.toJson())
        .put(
            "codecs",
            JSONObject()
                .put("video", videoCodecs.toJson())
                .put("audio", audioCodecs.toJson())
                .put("subtitle", subtitleCodecs.toJson()),
        ).put(
            "file_sizes",
            JSONArray(
                fileSizes.map {
                    JSONObject().put("bucket", it.range.wireName()).put("count", it.count.wireName())
                },
            ),
        ).put("total_size", totalSize.wireName())

private fun List<NamedCount>.toJson() =
    JSONArray(map { JSONObject().put("name", it.name).put("count", it.count.wireName()) })

/** `FROM1_TO9` as a server spells it: `from_1_to_9`. */
private fun Enum<*>.wireName(): String = name.lowercase().replace(Regex("(?<=[a-z])(?=[0-9])"), "_")
