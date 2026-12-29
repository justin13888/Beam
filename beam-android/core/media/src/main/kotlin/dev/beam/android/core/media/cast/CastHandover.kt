package dev.beam.android.core.media.cast

import android.content.res.Resources
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.ui.resolve
import uniffi.beam_client_core.MediaGrant
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.PartPosition
import uniffi.beam_client_core.PlaybackPart
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.Receiver
import uniffi.beam_client_core.partAbsoluteMs
import uniffi.beam_client_core.partLocate
import uniffi.beam_client_core.receiverSource

/** The version of a title a television is to play, and from where. */
internal data class CastHandover(
    /** The request, naming the version chosen. */
    val request: PlaybackRequest,
    /** Its parts, in order. */
    val parts: List<PlaybackPart>,
    /** Where to start. */
    val start: PartPosition,
    /** How many parts the version that was asked for has. */
    val askedPartCount: Int,
    private val source: MediaSourceView,
) {
    /**
     * Fetch a link to every part.
     *
     * The links are all the television is given to fetch with. Neither the
     * session nor the artwork, which needs one, goes to it.
     */
    suspend fun links(
        repository: PlaybackRepository,
        resources: Resources,
    ): CastLinks {
        val grants = parts.map { repository.mediaGrant(it.fileId) }
        return CastLinks(
            items = parts.zip(grants) { part, grant -> item(part, grant, resources) },
            expiresAtUnix = grants.minOf { it.expiresAtUnix },
        )
    }

    private fun item(
        part: PlaybackPart,
        grant: MediaGrant,
        resources: Resources,
    ): MediaItem =
        MediaItem
            .Builder()
            .setUri(grant.streamUrl)
            .setMediaId(part.fileId)
            .setMimeType(source.mimeType)
            .setMediaMetadata(
                MediaMetadata
                    .Builder()
                    .setMediaType(MediaMetadata.MEDIA_TYPE_MOVIE)
                    .setTitle(request.title)
                    .setSubtitle(request.subtitle?.resolve(resources))
                    .build(),
            ).build()
}

/** What a television fetches a title with, until [expiresAtUnix]. */
internal data class CastLinks(
    val items: List<MediaItem>,
    val expiresAtUnix: Long,
)

/**
 * What to hand a television for [request]: the version asked for where every
 * receiver plays it, else one they do, else null. Beam never converts a file
 * (ADR-0004).
 *
 * It starts at [atMs] of the whole title, or where [request] says when null.
 */
internal suspend fun PlaybackRepository.castHandover(
    request: PlaybackRequest,
    atMs: Long?,
): CastHandover? {
    val titleId = request.episodeId ?: request.mediaId.takeIf { it.isNotEmpty() } ?: return null
    val source = receiverSource(sources(titleId), request.fileId, Receiver.CAST) ?: return null
    val asked = playbackPlan(titleId, request.fileId)
    val isAsked = asked.parts.any { it.fileId == source.fileId }
    val plan = if (isAsked) asked else playbackPlan(titleId, source.fileId)
    val requested = asked.startOf(request)
    val start =
        if (isAsked && atMs == null) {
            requested
        } else {
            partLocate(plan.parts, atMs ?: partAbsoluteMs(asked.parts, requested.index, requested.offsetMs))
        }
    return CastHandover(
        request = request.copy(fileId = source.fileId),
        parts = plan.parts,
        start = start,
        askedPartCount = asked.parts.size,
        source = source,
    )
}

/** The resume position is within the file the request names, which is one part. */
private fun PlaybackPlan.startOf(request: PlaybackRequest) =
    PartPosition(index = startPartIndex, offsetMs = (request.startPositionSecs * MILLIS_PER_SECOND).toLong())

internal const val MILLIS_PER_SECOND: Double = 1_000.0

/** The title as it stands while [receiver] is being given it. */
internal fun PlaybackRequest.expectedOn(receiver: CastReceiver): PlaybackUiState =
    PlaybackUiState(
        request = this,
        isBuffering = true,
        positionMs = (startPositionSecs * MILLIS_PER_SECOND).toLong(),
        castingTo = receiver.name,
    )
