package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.AdminRepository
import uniffi.beam_client_core.AdminEvent
import uniffi.beam_client_core.AdminLogPage
import uniffi.beam_client_core.AdminStatus
import uniffi.beam_client_core.AdminUserPage
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.LibraryTelemetryPreview
import uniffi.beam_client_core.MatchCandidate
import uniffi.beam_client_core.MediaEnrichment
import uniffi.beam_client_core.MediaEnrichmentPage
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.PlaybackTelemetrySummary
import uniffi.beam_client_core.ScanJob
import uniffi.beam_client_core.ServerHealth
import uniffi.beam_client_core.UploadLimits
import uniffi.beam_client_core.UploadLimitsChange
import javax.inject.Inject
import javax.inject.Singleton

/** The demo's admin area while it is on, and the active server's otherwise. */
@Singleton
internal class SwitchedAdminRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: AdminRepository,
        private val demo: DemoAdminRepository,
    ) : AdminRepository {
        private val shown: AdminRepository get() = if (mode.isActive.value) demo else real

        override suspend fun status(): AdminStatus = shown.status()

        override suspend fun health(): ServerHealth = shown.health()

        override suspend fun users(
            first: UInt?,
            after: String?,
        ): AdminUserPage = shown.users(first, after)

        override suspend fun setUserDisabled(
            userId: String,
            disabled: Boolean,
        ) = shown.setUserDisabled(userId, disabled)

        override suspend fun logs(
            first: UInt?,
            after: String?,
        ): AdminLogPage = shown.logs(first, after)

        override suspend fun events(limit: UInt?): List<AdminEvent> = shown.events(limit)

        override suspend fun createLibrary(
            name: String,
            rootPath: String,
        ): LibrarySummary = shown.createLibrary(name, rootPath)

        override suspend fun deleteLibrary(libraryId: String) = shown.deleteLibrary(libraryId)

        override suspend fun scanLibrary(libraryId: String) = shown.scanLibrary(libraryId)

        override suspend fun scanJob(libraryId: String): ScanJob? = shown.scanJob(libraryId)

        override suspend fun refreshMetadata(mediaId: String) = shown.refreshMetadata(mediaId)

        override suspend fun playbackTelemetry(
            from: String?,
            to: String?,
        ): PlaybackTelemetrySummary = shown.playbackTelemetry(from, to)

        override suspend fun enrichment(
            status: EnrichmentStatus?,
            first: UInt?,
            after: String?,
        ): MediaEnrichmentPage = shown.enrichment(status, first, after)

        override suspend fun mediaEnrichment(mediaId: String): MediaEnrichment = shown.mediaEnrichment(mediaId)

        override suspend fun matchCandidates(
            mediaId: String,
            query: String?,
            year: UInt?,
        ): List<MatchCandidate> = shown.matchCandidates(mediaId, query, year)

        override suspend fun fixMatch(
            mediaId: String,
            externalRef: String,
        ): MediaEnrichment = shown.fixMatch(mediaId, externalRef)

        override suspend fun clearMatch(mediaId: String) = shown.clearMatch(mediaId)

        override suspend fun setFieldLocks(
            mediaId: String,
            fields: List<MetadataField>,
        ): MediaEnrichment = shown.setFieldLocks(mediaId, fields)

        override suspend fun libraryTelemetryPreview(): LibraryTelemetryPreview = shown.libraryTelemetryPreview()

        override suspend fun uploadLimits(): UploadLimits = shown.uploadLimits()

        override suspend fun setUploadLimits(limits: UploadLimits): UploadLimitsChange = shown.setUploadLimits(limits)

        override suspend fun clearUploadLimits(): UploadLimits = shown.clearUploadLimits()
    }
