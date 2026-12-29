package dev.beam.android.feature.detail

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.network.NetworkAvailability
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.download.DownloadRepository
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.MediaDetail
import javax.inject.Inject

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
        preferences: PreferencesRepository,
        private val servers: ServerRepository,
        network: NetworkAvailability,
        savedStateHandle: SavedStateHandle,
    ) : ViewModel() {
        private val mediaId: String =
            requireNotNull(savedStateHandle["mediaId"]) {
                "the detail screen needs a mediaId"
            }

        private val versions = VersionChooser(mediaId, playback, preferences, network)

        /** Learning the link's speed, which the page does not wait for. */
        private var measuring: Job? = null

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

        /** The page is out of sight, as when a film starts: what is left of the link is the film's. */
        public fun onHidden() {
            measuring?.cancel()
            mutableState.update { current -> current.mapValue { it.copy(isMeasuring = false) } }
        }

        /** The viewer allows the data it takes to measure a metered connection. */
        public fun measureLink() {
            mutableState.update { current -> current.mapValue { it.copy(isMeasuring = true) } }
            chooseByLink(isAllowed = true)
        }

        /** Choose again once the link's speed is known. A version picked by hand is played as picked, whatever this says. */
        private fun chooseByLink(isAllowed: Boolean = false) {
            measuring?.cancel()
            measuring =
                viewModelScope.launch {
                    val shown = mutableState.value.previous()?.selection
                    val fitting = versions.chooseByLink(shown, isAllowed)
                    val downloaded = fitting?.let { downloads.downloadedOf(it) }
                    val offers = versions.offersMeasuring(fitting ?: shown)
                    mutableState.update { current ->
                        current.mapValue {
                            it.copy(
                                selection = fitting ?: it.selection,
                                downloadedFileIds = downloaded ?: it.downloadedFileIds,
                                offersMeasuring = offers,
                                isMeasuring = false,
                            )
                        }
                    }
                }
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
                val selection = versions.choose(sources)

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
                chooseByLink()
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
                servers.downloadRefusal()?.let {
                    setMessage(it)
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
