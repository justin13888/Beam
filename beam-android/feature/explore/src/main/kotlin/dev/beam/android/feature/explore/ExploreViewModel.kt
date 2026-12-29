package dev.beam.android.feature.explore

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.newIn
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.UiText
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.CursorPager
import uniffi.beam_client_core.MediaLanguages
import uniffi.beam_client_core.MediaSortField
import uniffi.beam_client_core.MediaSummary
import uniffi.beam_client_core.MediaTypeFilter
import uniffi.beam_client_core.SortOrder
import javax.inject.Inject

/** The catalog, with whatever filters are applied. */
public data class ExploreUiState(
    /** Titles loaded so far, across every page fetched. */
    val items: List<MediaSummary> = emptyList(),
    /** Genres offered as filter chips. */
    val genres: List<String> = emptyList(),
    /** What the viewer has typed into the search field. */
    val query: String = "",
    /** The genre filter, or null for all genres. */
    val genre: String? = null,
    /** Films, series, or both. */
    val mediaType: MediaTypeFilter? = null,
    /** Languages offered by the two language filters. */
    val languages: MediaLanguages = MediaLanguages(audio = emptyList(), subtitle = emptyList()),
    /** The audio language filter, as a language tag, or null for any. */
    val audioLanguage: String? = null,
    /** The subtitle language filter, as a language tag, or null for any. */
    val subtitleLanguage: String? = null,
    /** What to order by. */
    val sortBy: MediaSortField = MediaSortField.TITLE,
    /** Which direction to order in. */
    val sortOrder: SortOrder = SortOrder.ASCENDING,
    /** Whether the first page is in flight. */
    val isLoading: Boolean = false,
    /** Whether a further page is in flight. */
    val isLoadingMore: Boolean = false,
    /** Whether the server says there is more to fetch. */
    val hasMore: Boolean = false,
    /** Why the last attempt failed. */
    val error: UiText? = null,
) {
    /** Whether any filter narrows the catalog. */
    public val hasFilters: Boolean
        get() =
            query.isNotBlank() ||
                genre != null ||
                mediaType != null ||
                audioLanguage != null ||
                subtitleLanguage != null
}

/**
 * Browsing and searching the catalog.
 *
 * Search is debounced, which matters more here than in most places: every
 * keystroke would otherwise be a query against the whole catalog, and the
 * results for a half-typed word are never what the viewer wanted. The cursor
 * is reset whenever a filter changes, because a cursor is only meaningful
 * within the query that produced it -- reusing one across a filter change
 * returns a page from the middle of a different result set.
 *
 * Opened from a library, it is that library's titles: the destination's
 * `libraryId` goes out with every page, and the filters narrow within it. A
 * library is fixed for the screen's lifetime, so it never resets the cursor.
 */
@OptIn(FlowPreview::class)
@HiltViewModel
public class ExploreViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
        // Empty on the explore tab; a library's destination provides its id.
        savedStateHandle: SavedStateHandle,
    ) : ViewModel() {
        /** The library this screen lists, or null for the whole catalog. */
        private val libraryId: String? = savedStateHandle["libraryId"]

        private val mutableState = MutableStateFlow(ExploreUiState())
        public val state: StateFlow<ExploreUiState> = mutableState.asStateFlow()

        /**
         * The core's cursor rules: a page without a cursor keeps the position,
         * and a title that the shifting catalog repeats on a later page is
         * listed once.
         */
        private val pager = CursorPager()
        private var inFlight: Job? = null

        init {
            addCloseable(pager)
            viewModelScope.launch {
                runCatching { catalog.genres() }
                    .onSuccess { genres -> mutableState.update { it.copy(genres = genres) } }
            }
            viewModelScope.launch {
                runCatching { catalog.languages(libraryId) }
                    .onSuccess { languages -> mutableState.update { it.copy(languages = languages) } }
            }
            viewModelScope.launch {
                mutableState
                    .map { it.query }
                    .distinctUntilChanged()
                    // Dropped, because the first emission is the initial empty
                    // query, which the explicit reload below already covers.
                    // Without this the screen fetches its first page twice.
                    .drop(1)
                    .debounce(SEARCH_DEBOUNCE_MS)
                    .collect { reload() }
            }
            reload()
        }

        /** The viewer typed in the search field. */
        public fun onQueryChange(value: String) {
            mutableState.update { it.copy(query = value) }
        }

        /** Restrict to one genre, or clear the restriction. */
        public fun onGenreChange(genre: String?) {
            mutableState.update { it.copy(genre = genre) }
            reload()
        }

        /** Restrict to films, series, or neither. */
        public fun onMediaTypeChange(mediaType: MediaTypeFilter?) {
            mutableState.update { it.copy(mediaType = mediaType) }
            reload()
        }

        /** Restrict to titles with audio in one language, or clear the restriction. */
        public fun onAudioLanguageChange(language: String?) {
            mutableState.update { it.copy(audioLanguage = language) }
            reload()
        }

        /** Restrict to titles with subtitles in one language, or clear the restriction. */
        public fun onSubtitleLanguageChange(language: String?) {
            mutableState.update { it.copy(subtitleLanguage = language) }
            reload()
        }

        /** Change the ordering. */
        public fun onSortChange(
            sortBy: MediaSortField,
            sortOrder: SortOrder,
        ) {
            mutableState.update { it.copy(sortBy = sortBy, sortOrder = sortOrder) }
            reload()
        }

        /** Clear every filter. */
        public fun clearFilters() {
            mutableState.update {
                it.copy(
                    query = "",
                    genre = null,
                    mediaType = null,
                    audioLanguage = null,
                    subtitleLanguage = null,
                )
            }
            reload()
        }

        /** Fetch the first page again, discarding what is loaded. */
        public fun reload() {
            inFlight?.cancel()
            pager.reset()
            pager.beginRequest()
            mutableState.update { it.copy(isLoading = true, error = null) }
            inFlight =
                viewModelScope.launch {
                    fetch(replacing = true)
                }
        }

        /** Fetch the next page, if there is one. */
        public fun loadMore() {
            val current = mutableState.value
            if (!current.hasMore || current.isLoadingMore || current.isLoading) return
            if (!pager.beginRequest()) return

            mutableState.update { it.copy(isLoadingMore = true) }
            inFlight =
                viewModelScope.launch {
                    fetch(replacing = false)
                }
        }

        private suspend fun fetch(replacing: Boolean) {
            val current = mutableState.value
            try {
                val page =
                    catalog.browse(
                        BrowseQuery(
                            first = PAGE_SIZE,
                            after = pager.cursor(),
                            sortBy = current.sortBy,
                            sortOrder = current.sortOrder,
                            mediaType = current.mediaType,
                            genre = current.genre,
                            year = null,
                            yearFrom = null,
                            yearTo = null,
                            query = current.query.trim().takeIf(String::isNotEmpty),
                            minRating = null,
                            libraryId = libraryId,
                            audioLanguage = current.audioLanguage,
                            subtitleLanguage = current.subtitleLanguage,
                        ),
                    )
                val advance = pager.completeRequest(page.items.map { it.id }, page.endCursor, page.hasNextPage)
                val fresh = page.items.newIn(advance) { it.id }
                mutableState.update {
                    it.copy(
                        items = if (replacing) fresh else it.items + fresh,
                        hasMore = advance.hasNextPage,
                        isLoading = false,
                        isLoadingMore = false,
                        error = null,
                    )
                }
            } catch (failure: BeamException) {
                pager.failRequest()
                mutableState.update {
                    it.copy(
                        isLoading = false,
                        isLoadingMore = false,
                        error = failure.toFailure().message,
                    )
                }
            }
        }

        private companion object {
            const val PAGE_SIZE: UInt = 40u
        }
    }

/**
 * How long typing must pause before it is searched for. Matches `beam-web`'s,
 * so the two clients feel the same rather than one seeming laggier than the
 * other.
 */
internal const val SEARCH_DEBOUNCE_MS: Long = 300L
