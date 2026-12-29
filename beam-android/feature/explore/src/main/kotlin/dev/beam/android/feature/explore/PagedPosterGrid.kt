package dev.beam.android.feature.explore

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.ui.PosterGrid
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus

/**
 * A [PagedListViewModel]'s list as a grid of tiles, or why there is none.
 *
 * @param emptyTitle what an empty list is called, with [emptyDescription] why
 *   it is empty.
 */
@Composable
internal fun <T> PagedPosterGrid(
    state: PagedListState<T>,
    idOf: (T) -> String,
    emptyTitle: String,
    emptyDescription: String,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    card: @Composable (T) -> Unit,
) {
    // As on explore: a retry that works takes its button away, and the
    // content then has the remote to place.
    var retries by remember { mutableIntStateOf(0) }
    val entry = key(retries) { rememberEntryFocus() }
    Box(modifier = modifier.fillMaxSize()) {
        when {
            state.items.isNotEmpty() -> {
                PosterGrid(
                    modifier = Modifier.entryFocus(entry),
                    itemCount = state.items.size,
                    onLoadMore = onLoadMore.takeIf { state.hasMore },
                ) {
                    items(state.items, key = idOf) { card(it) }
                }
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

            else -> {
                BeamEmptyState(
                    title = emptyTitle,
                    description = emptyDescription,
                    modifier = Modifier.clearOfNavigationBar(),
                )
            }
        }
        if (state.isLoadingMore || (state.isLoading && state.items.isNotEmpty())) {
            LinearProgressIndicator(
                modifier = Modifier.align(Alignment.BottomCenter).clearOfNavigationBar().fillMaxWidth(),
            )
        }
    }
}
