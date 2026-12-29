package dev.beam.android.feature.detail

import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import uniffi.beam_client_core.CollectionRef
import uniffi.beam_client_core.CreditedPerson
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SourceSelection

/** Everything one title's page shows. */
public data class DetailUiState(
    /** The title itself. */
    val detail: MediaDetail,
    /** Which season's episodes are on screen. */
    val selectedSeason: UInt? = null,
    /** Every file behind the title, playable or not. */
    val sources: List<MediaSourceView> = emptyList(),
    /** The file that would play, and why. */
    val selection: SourceSelection? = null,
    /** Whether the viewer may be asked to spend the data that measuring the connection takes. */
    val offersMeasuring: Boolean = false,
    /** Whether it is being measured at their asking. */
    val isMeasuring: Boolean = false,
    /** Whether the source picker is open. */
    val isPickingSource: Boolean = false,
    /** Files downloaded in full, so the action reads "Play offline"; read at each load. */
    val downloadedFileIds: Set<String> = emptySet(),
    /** What the last action reported, for a snackbar. */
    val message: UiText? = null,
) {
    /** The seasons, for a series; empty for a film. */
    public val seasons: List<uniffi.beam_client_core.SeasonSummary>
        get() = (detail as? MediaDetail.Show)?.seasons.orEmpty()

    /** The people in its cast, top-billed first; empty while none is known. */
    public val cast: List<CreditedPerson>
        get() =
            when (detail) {
                is MediaDetail.Movie -> detail.cast
                is MediaDetail.Show -> detail.cast
            }

    /** The people in its crew. */
    public val crew: List<CreditedPerson>
        get() =
            when (detail) {
                is MediaDetail.Movie -> detail.crew
                is MediaDetail.Show -> detail.crew
            }

    /** The collection a film is in; null for one in none, and for a series. */
    public val collection: CollectionRef?
        get() = (detail as? MediaDetail.Movie)?.collection

    /** The episodes of the selected season. */
    public val episodes: List<EpisodeSummary>
        get() = seasons.firstOrNull { it.seasonNumber == selectedSeason }?.episodes.orEmpty()

    /** The title's own summary, whichever kind it is. */
    public val summary: uniffi.beam_client_core.MediaSummary
        get() =
            when (detail) {
                is MediaDetail.Movie -> detail.summary
                is MediaDetail.Show -> detail.summary
            }

    /**
     * Whether the chosen file plays only in software.
     *
     * Worth saying out loud: software decoding of a 4K HEVC stream will drain
     * the battery and may drop frames, and a viewer who knows that can pick a
     * smaller file instead of concluding the app is broken.
     */
    public val isSoftwareOnly: Boolean
        get() = selection?.playability is Playability.Software

    /** Whether Play resumes part-way, so starting over is worth offering as its own action. */
    public val canResume: Boolean
        get() = summary.startPositionSecs > 0.0

    /**
     * What Play hands the player: the chosen file, from where the core says
     * the title starts -- its resume point, or 0 for one not started or near
     * its end (issue #466) -- or from 0 when the viewer asked to start over.
     */
    public fun play(fromBeginning: Boolean = false): PlaybackRequest? =
        selection?.source?.let { source ->
            request(source.fileId, null, summary.title, if (fromBeginning) 0.0 else summary.startPositionSecs)
        }

    /** A file the viewer picked by hand: pinned, and resumed like Play, since progress is the title's. */
    public fun playPicked(source: MediaSourceView): PlaybackRequest =
        request(source.fileId, null, summary.title, summary.startPositionSecs).copy(isSourcePicked = true)

    /** One episode, from where the core says it starts; `null` for one with no file. */
    public fun playEpisode(episode: EpisodeSummary): PlaybackRequest? =
        episode.fileId?.let { fileId -> request(fileId, episode.id, episode.title, episode.startPositionSecs) }

    private fun request(
        fileId: String,
        episodeId: String?,
        title: String,
        startPositionSecs: Double,
    ) = PlaybackRequest(
        mediaId = summary.id,
        episodeId = episodeId,
        fileId = fileId,
        title = title,
        startPositionSecs = startPositionSecs,
    )
}
