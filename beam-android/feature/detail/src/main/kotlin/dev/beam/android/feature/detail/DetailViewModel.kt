package dev.beam.android.feature.detail

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.download.DownloadRepository
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SourceSelection
import javax.inject.Inject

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

/**
 * One title's page.
 *
 * The source list is loaded alongside the detail rather than when the picker
 * opens, because the *play* action needs it: which file plays is a per-device
 * decision the core makes from the capability profile, and it has to be
 * settled before the button does anything.
 */
@HiltViewModel
public class DetailViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
        private val playback: PlaybackRepository,
        private val downloads: DownloadRepository,
        private val preferences: PreferencesRepository,
        private val servers: ServerRepository,
        savedStateHandle: SavedStateHandle,
    ) : ViewModel() {
        private val mediaId: String =
            requireNotNull(savedStateHandle["mediaId"]) {
                "the detail screen needs a mediaId"
            }

        private val mutableState = MutableStateFlow<LoadState<DetailUiState>>(LoadState.Idle)
        public val state: StateFlow<LoadState<DetailUiState>> = mutableState.asStateFlow()

        init {
            refresh()
        }

        /** Reload the title. */
        public fun refresh() {
            mutableState.value = LoadState.Loading(mutableState.value.previous())
            viewModelScope.launch { reload() }
        }

        /**
         * The page is back on screen: reread the title in place, since this outlives the page
         * under the player and a stale start would resume from -- and report over the server's
         * newer point -- where the viewer was before (#466). A first visit's load is in flight.
         */
        public fun onShown() {
            if (mutableState.value !is LoadState.Loading) viewModelScope.launch { reload() }
        }

        /**
         * Mark [id] -- this title, one of its seasons, or one of its episodes
         * -- watched or unwatched, then read the title back.
         *
         * Read back rather than patched locally: marking a season marks each
         * of its episodes, and a show's own state follows from its episodes',
         * so only the server's answer says what every row now reads.
         */
        public fun setWatched(
            id: String,
            watched: Boolean,
        ) {
            viewModelScope.launch {
                val outcome =
                    runCatching {
                        if (watched) playback.markWatched(id) else playback.markUnwatched(id)
                    }
                outcome.onFailure { error ->
                    setMessage(
                        (error as? BeamException)?.toFailure()?.message
                            ?: uiText(
                                if (watched) R.string.detail_watched_failed else R.string.detail_unwatched_failed,
                            ),
                    )
                }
                if (outcome.isSuccess) reload()
            }
        }

        /**
         * The load itself, so a mark can await it. Keeps the season on screen
         * when it still exists: a reload after marking an episode of season 3
         * that jumped back to season 1 would lose the viewer's place.
         */
        private suspend fun reload() {
            try {
                val detail = catalog.detail(mediaId)
                // Sources are fetched separately and are allowed to fail: a
                // title whose files cannot be listed is still worth showing,
                // and the page degrades to "unavailable" rather than to an
                // error page with no information on it at all.
                val sources = runCatching { playback.sources(mediaId) }.getOrDefault(emptyList())
                val policy =
                    preferences.preferences
                        .first()
                        .quality
                        .asPolicy()
                val selection = runCatching { playback.selectSource(mediaId, policy) }.getOrNull()

                val previous = mutableState.value.previous()
                val seasons = (detail as? MediaDetail.Show)?.seasons.orEmpty()
                mutableState.value =
                    LoadState.Success(
                        DetailUiState(
                            detail = detail,
                            selectedSeason =
                                previous
                                    ?.selectedSeason
                                    ?.takeIf { kept -> seasons.any { it.seasonNumber == kept } }
                                    ?: seasons.firstOrNull()?.seasonNumber,
                            sources = sources,
                            selection = selection,
                            downloadedFileIds = downloads.downloadedOf(selection),
                        ),
                    )
            } catch (failure: BeamException) {
                val reason = failure.toFailure()
                mutableState.value =
                    LoadState.Failure(
                        reason.message,
                        reason.retryable,
                        mutableState.value.previous(),
                    )
            }
        }

        /** Show a different season's episodes. */
        public fun selectSeason(seasonNumber: UInt) {
            mutableState.update { current ->
                current.mapValue { it.copy(selectedSeason = seasonNumber) }
            }
        }

        /** Open or close the source picker. */
        public fun setPickingSource(open: Boolean) {
            mutableState.update { current ->
                current.mapValue { it.copy(isPickingSource = open) }
            }
        }

        /**
         * Queue a file for offline playback.
         *
         * The core queues it on the active server, which it records as the
         * download's own, so a removed server can take its files with it.
         * Checked here first only to say why nothing was queued.
         */
        public fun download(
            fileId: String,
            title: String,
            subtitle: String? = null,
        ) {
            viewModelScope.launch {
                val serverId = runCatching { servers.activeServer()?.id }.getOrNull()
                if (serverId == null) {
                    setMessage(uiText(R.string.detail_download_needs_sign_in))
                    return@launch
                }
                val outcome =
                    runCatching {
                        downloads.enqueue(
                            fileId = fileId,
                            mediaId = mediaId,
                            title = title,
                            subtitle = subtitle,
                            posterUrl =
                                mutableState.value
                                    .previous()
                                    ?.summary
                                    ?.posterUrl,
                        )
                    }
                setMessage(
                    outcome.fold(
                        onSuccess = { uiText(R.string.detail_download_started, title) },
                        onFailure = { error ->
                            (error as? BeamException)?.toFailure()?.message
                                ?: uiText(R.string.detail_download_failed)
                        },
                    ),
                )
            }
        }

        /** Dismiss whatever the last action reported. */
        public fun clearMessage(): Unit = setMessage(null)

        private fun setMessage(message: UiText?) {
            mutableState.update { current -> current.mapValue { it.copy(message = message) } }
        }

        private fun LoadState<DetailUiState>.previous(): DetailUiState? =
            when (this) {
                is LoadState.Success -> value
                is LoadState.Loading -> previous
                is LoadState.Failure -> previous
                LoadState.Idle -> null
            }

        private fun LoadState<DetailUiState>.mapValue(
            transform: (DetailUiState) -> DetailUiState,
        ): LoadState<DetailUiState> =
            when (this) {
                is LoadState.Success -> LoadState.Success(transform(value))
                else -> this
            }
    }
