package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.AdminRepository
import uniffi.beam_client_core.AdminCounts
import uniffi.beam_client_core.AdminEvent
import uniffi.beam_client_core.AdminLogPage
import uniffi.beam_client_core.AdminStatus
import uniffi.beam_client_core.AdminUserPage
import uniffi.beam_client_core.EnrichmentCounts
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.LibraryTelemetryPreview
import uniffi.beam_client_core.MatchCandidate
import uniffi.beam_client_core.MediaEnrichment
import uniffi.beam_client_core.MediaEnrichmentPage
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.PinSource
import uniffi.beam_client_core.PlaybackTelemetrySummary
import uniffi.beam_client_core.RecentScan
import uniffi.beam_client_core.ScanJob
import uniffi.beam_client_core.ServerHealth
import uniffi.beam_client_core.UploadLimits
import uniffi.beam_client_core.UploadLimitsChange
import javax.inject.Inject
import javax.inject.Singleton

/** The demo's admin area: what it reports is sample data, and what is changed there holds for the visit. */
@Singleton
internal class DemoAdminRepository
    @Inject
    constructor(
        private val worlds: DemoWorlds,
    ) : AdminRepository {
        private var current: DemoAdmin? = null

        /** This visit's administrative side, replaced with the world it is about. */
        private val admin: DemoAdmin
            get() {
                val world = worlds.world
                return current?.takeIf { it.world === world } ?: DemoAdmin(world).also { current = it }
            }

        override suspend fun status(): AdminStatus {
            val admin = admin
            val world = admin.world
            val titles = admin.enrichments()
            return AdminStatus(
                version = admin.version,
                uptimeSecs = admin.uptimeSecs,
                counts =
                    AdminCounts(
                        libraries = world.libraries.size.toULong(),
                        files = world.titles.sumOf { it.playables.size }.toULong(),
                        users = admin.users.size.toULong(),
                    ),
                enrichment =
                    EnrichmentCounts(
                        pending = titles.count { it.status == EnrichmentStatus.PENDING }.toULong(),
                        enriched = titles.count { it.status == EnrichmentStatus.ENRICHED }.toULong(),
                        failed = titles.count { it.status == EnrichmentStatus.FAILED }.toULong(),
                        unmatched = titles.count { it.status == EnrichmentStatus.UNMATCHED }.toULong(),
                    ),
                recentScans = admin.events.map { RecentScan(it.level, it.message, it.timestampUnix) },
            )
        }

        override suspend fun health(): ServerHealth = ServerHealth("ok", admin.version, admin.uptimeSecs, "ok")

        override suspend fun users(
            first: UInt?,
            after: String?,
        ): AdminUserPage {
            val users = admin.users
            val page = users.demoPage(first, after)
            return AdminUserPage(page.items, users.size.toULong(), page.endCursor, page.hasNextPage)
        }

        override suspend fun setUserDisabled(
            userId: String,
            disabled: Boolean,
        ) = admin.users.replaceAll { if (it.id == userId) it.copy(disabled = disabled) else it }

        override suspend fun logs(
            first: UInt?,
            after: String?,
        ): AdminLogPage {
            val logs = admin.logs()
            val page = logs.demoPage(first, after)
            return AdminLogPage(page.items, logs.size.toULong(), page.endCursor, page.hasNextPage)
        }

        override suspend fun events(limit: UInt?): List<AdminEvent> {
            val events = admin.events
            return limit?.let { events.take(it.toInt()) } ?: events.toList()
        }

        override suspend fun createLibrary(
            name: String,
            rootPath: String,
        ): LibrarySummary {
            val world = worlds.world
            return LibrarySummary(
                id = "${DEMO_ID_PREFIX}library-${world.nowUnix()}-${world.libraries.size}",
                name = name,
                description = null,
                size = 0u,
                lastScanFileCount = null,
                lastScanStartedAtUnix = null,
                lastScanFinishedAtUnix = null,
            ).also { world.libraries += it }
        }

        override suspend fun deleteLibrary(libraryId: String) {
            worlds.world.libraries.removeAll { it.id == libraryId }
        }

        override suspend fun scanLibrary(libraryId: String) = admin.startScan(libraryId)

        override suspend fun scanJob(libraryId: String): ScanJob? = admin.scanJob(libraryId)

        override suspend fun refreshMetadata(mediaId: String) {
            admin.enrichment(mediaId)
        }

        override suspend fun playbackTelemetry(
            from: String?,
            to: String?,
        ): PlaybackTelemetrySummary = admin.playbackTelemetry(from, to)

        override suspend fun enrichment(
            status: EnrichmentStatus?,
            first: UInt?,
            after: String?,
        ): MediaEnrichmentPage {
            val rows = admin.enrichments().filter { status == null || it.status == status }
            val page = rows.demoPage(first, after)
            return MediaEnrichmentPage(page.items, rows.size.toULong(), page.endCursor, page.hasNextPage)
        }

        override suspend fun mediaEnrichment(mediaId: String): MediaEnrichment = admin.enrichment(mediaId)

        /** The title itself, under its own name: there is no provider to search. */
        override suspend fun matchCandidates(
            mediaId: String,
            query: String?,
            year: UInt?,
        ): List<MatchCandidate> {
            val title = worlds.world.title(mediaId)
            val candidate = MatchCandidate(admin.providerRef(title), title.title, null, title.year, score = 0.98)
            return listOf(candidate).filter { found ->
                (query == null || found.title.contains(query, ignoreCase = true)) &&
                    (year == null || found.year == year)
            }
        }

        override suspend fun fixMatch(
            mediaId: String,
            externalRef: String,
        ): MediaEnrichment =
            admin.change(mediaId) {
                it.copy(
                    status = EnrichmentStatus.ENRICHED,
                    matchedRef = externalRef,
                    matchConfidence = null,
                    pinnedRef = externalRef,
                    pinSource = PinSource.ADMIN,
                    lastError = null,
                )
            }

        override suspend fun clearMatch(mediaId: String) {
            admin.change(mediaId) { it.copy(pinnedRef = null, pinSource = null) }
        }

        override suspend fun setFieldLocks(
            mediaId: String,
            fields: List<MetadataField>,
        ): MediaEnrichment = admin.change(mediaId) { it.copy(lockedFields = fields) }

        override suspend fun libraryTelemetryPreview(): LibraryTelemetryPreview = admin.libraryReport()

        override suspend fun uploadLimits(): UploadLimits = admin.uploadLimits

        override suspend fun setUploadLimits(limits: UploadLimits): UploadLimitsChange = admin.setUploadLimits(limits)

        override suspend fun clearUploadLimits(): UploadLimits =
            DemoAdmin.CONFIGURED_UPLOAD_LIMITS.also { admin.uploadLimits = it }
    }
