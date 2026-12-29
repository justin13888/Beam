package dev.beam.android.feature.explore

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.SwapVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.ui.MediaGrid
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.remoteRow
import uniffi.beam_client_core.MediaSortField
import uniffi.beam_client_core.MediaTypeFilter
import uniffi.beam_client_core.SortOrder

/**
 * Explore, wired to its view model.
 *
 * @param links the other ways into the catalog, offered where this is the
 *   whole of it and not one library.
 */
@Composable
public fun ExploreRoute(
    onOpenMedia: (String) -> Unit,
    modifier: Modifier = Modifier,
    links: CatalogLinks? = null,
    viewModel: ExploreViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    ExploreScreen(
        state = state,
        onQueryChange = viewModel::onQueryChange,
        onGenreChange = viewModel::onGenreChange,
        onMediaTypeChange = viewModel::onMediaTypeChange,
        onAudioLanguageChange = viewModel::onAudioLanguageChange,
        onSubtitleLanguageChange = viewModel::onSubtitleLanguageChange,
        onSortChange = viewModel::onSortChange,
        onClearFilters = viewModel::clearFilters,
        onLoadMore = viewModel::loadMore,
        onRetry = viewModel::reload,
        onOpenMedia = onOpenMedia,
        modifier = modifier,
        links = links,
    )
}

/** Explore, as a function of its state. */
@Composable
internal fun ExploreScreen(
    state: ExploreUiState,
    onQueryChange: (String) -> Unit,
    onGenreChange: (String?) -> Unit,
    onMediaTypeChange: (MediaTypeFilter?) -> Unit,
    onAudioLanguageChange: (String?) -> Unit,
    onSubtitleLanguageChange: (String?) -> Unit,
    onSortChange: (MediaSortField, SortOrder) -> Unit,
    onClearFilters: () -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    onOpenMedia: (String) -> Unit,
    modifier: Modifier = Modifier,
    links: CatalogLinks? = null,
) {
    // Started again by each "Try again": a retry that works takes that button
    // away, and the content then has the remote to place.
    var retries by remember { mutableIntStateOf(0) }
    val entry = key(retries) { rememberEntryFocus() }
    Column(modifier = modifier.fillMaxSize()) {
        SearchField(query = state.query, onQueryChange = onQueryChange)

        FilterBar(
            state = state,
            links = links,
            onGenreChange = onGenreChange,
            onMediaTypeChange = onMediaTypeChange,
            onAudioLanguageChange = onAudioLanguageChange,
            onSubtitleLanguageChange = onSubtitleLanguageChange,
            onSortChange = onSortChange,
            onClearFilters = onClearFilters,
        )

        // A thin bar rather than replacing the grid: a filter change should
        // not blank out results the viewer is still reading, and the new
        // results replace them the moment they arrive.
        if (state.isLoading && state.items.isNotEmpty()) {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
        }

        Box(modifier = Modifier.fillMaxSize()) {
            when {
                state.items.isNotEmpty() -> {
                    MediaGrid(
                        items = state.items,
                        onItemClick = { onOpenMedia(it.id) },
                        onLoadMore = onLoadMore.takeIf { state.hasMore },
                        modifier = Modifier.entryFocus(entry),
                    )
                }

                state.isLoading -> {
                    BeamLoading()
                }

                state.error != null -> {
                    BeamErrorState(
                        message = state.error.asString(),
                        onRetry = {
                            retries++
                            onRetry()
                        },
                        modifier = Modifier.clearOfNavigationBar().entryFocus(entry),
                    )
                }

                state.hasFilters -> {
                    BeamEmptyState(
                        title = stringResource(R.string.explore_no_matches_title),
                        description = stringResource(R.string.explore_no_matches_description),
                        actionLabel = stringResource(R.string.explore_clear_filters),
                        onAction = onClearFilters,
                        modifier = Modifier.clearOfNavigationBar(),
                    )
                }

                else -> {
                    BeamEmptyState(
                        title = stringResource(R.string.explore_empty_title),
                        description = stringResource(R.string.explore_empty_description),
                        modifier = Modifier.clearOfNavigationBar(),
                    )
                }
            }

            if (state.isLoadingMore) {
                LinearProgressIndicator(
                    modifier =
                        Modifier
                            .align(Alignment.BottomCenter)
                            .clearOfNavigationBar()
                            .fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun FilterBar(
    state: ExploreUiState,
    links: CatalogLinks?,
    onGenreChange: (String?) -> Unit,
    onMediaTypeChange: (MediaTypeFilter?) -> Unit,
    onAudioLanguageChange: (String?) -> Unit,
    onSubtitleLanguageChange: (String?) -> Unit,
    onSortChange: (MediaSortField, SortOrder) -> Unit,
    onClearFilters: () -> Unit,
) {
    LazyRow(
        contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
        horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().remoteRow(),
    ) {
        links?.let { catalogLinks(it) }
        item(key = "sort") {
            SortChip(state = state, onSortChange = onSortChange)
        }
        item(key = "type-movie") {
            FilterChip(
                selected = state.mediaType == MediaTypeFilter.MOVIE,
                onClick = {
                    onMediaTypeChange(
                        MediaTypeFilter.MOVIE.takeIf { state.mediaType != it },
                    )
                },
                label = { Text(stringResource(R.string.explore_filter_movies)) },
            )
        }
        item(key = "type-show") {
            FilterChip(
                selected = state.mediaType == MediaTypeFilter.SHOW,
                onClick = {
                    onMediaTypeChange(
                        MediaTypeFilter.SHOW.takeIf { state.mediaType != it },
                    )
                },
                label = { Text(stringResource(R.string.explore_filter_shows)) },
            )
        }
        languageFilters(state, onAudioLanguageChange, onSubtitleLanguageChange)
        items(state.genres, key = { "genre-$it" }) { genre ->
            FilterChip(
                selected = state.genre == genre,
                onClick = { onGenreChange(genre.takeIf { state.genre != it }) },
                label = { Text(genre) },
            )
        }
        if (state.hasFilters) {
            item(key = "clear") {
                FilterChip(
                    selected = false,
                    onClick = onClearFilters,
                    label = { Text(stringResource(R.string.explore_filter_clear)) },
                    leadingIcon = { Icon(Icons.Rounded.Close, contentDescription = null) },
                )
            }
        }
    }
}

@Composable
private fun SortChip(
    state: ExploreUiState,
    onSortChange: (MediaSortField, SortOrder) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }

    // The chip shows only the field; a screen reader is told what it is for.
    val sortBy = stringResource(R.string.explore_sort_by, stringResource(state.sortBy.label()))
    Box {
        FilterChip(
            selected = false,
            onClick = { expanded = true },
            label = { Text(stringResource(state.sortBy.label())) },
            leadingIcon = { Icon(Icons.Rounded.SwapVert, contentDescription = null) },
            modifier = Modifier.semantics { contentDescription = sortBy },
        )
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            MediaSortField.entries.forEach { field ->
                DropdownMenuItem(
                    text = { Text(stringResource(field.label())) },
                    onClick = {
                        // Selecting the field already in use reverses it,
                        // which is what a viewer expects from a sort control
                        // and saves a separate direction toggle.
                        val order = if (field == state.sortBy) state.sortOrder.flipped() else field.defaultOrder()
                        onSortChange(field, order)
                        expanded = false
                    },
                )
            }
        }
    }
}

/** The string resource naming this field in the sort menu. */
internal fun MediaSortField.label(): Int =
    when (this) {
        MediaSortField.TITLE -> R.string.explore_sort_title
        MediaSortField.YEAR -> R.string.explore_sort_year
        MediaSortField.RATING -> R.string.explore_sort_rating
        MediaSortField.DATE_ADDED -> R.string.explore_sort_date_added
        MediaSortField.RUNTIME -> R.string.explore_sort_runtime
    }

/**
 * The direction a field is most useful in first.
 *
 * Alphabetical A-Z, but newest and highest-rated first: sorting by rating and
 * being shown the worst titles is never what was meant.
 */
internal fun MediaSortField.defaultOrder(): SortOrder =
    when (this) {
        MediaSortField.TITLE -> SortOrder.ASCENDING
        MediaSortField.RUNTIME -> SortOrder.ASCENDING
        MediaSortField.YEAR -> SortOrder.DESCENDING
        MediaSortField.RATING -> SortOrder.DESCENDING
        MediaSortField.DATE_ADDED -> SortOrder.DESCENDING
    }

internal fun SortOrder.flipped(): SortOrder =
    if (this ==
        SortOrder.ASCENDING
    ) {
        SortOrder.DESCENDING
    } else {
        SortOrder.ASCENDING
    }
