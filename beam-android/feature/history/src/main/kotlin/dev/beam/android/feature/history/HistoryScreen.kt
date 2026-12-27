package dev.beam.android.feature.history

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.designsystem.component.WatchProgressBar
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.remotePlace
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import uniffi.beam_client_core.HistoryEntry
import java.text.DateFormat
import java.util.Date

/** History, wired to its view model. */
@Composable
public fun HistoryRoute(
    onOpenMedia: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: HistoryViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    HistoryScreen(
        state = state,
        onOpenMedia = onOpenMedia,
        onLoadMore = viewModel::loadMore,
        onRetry = viewModel::refresh,
        modifier = modifier,
    )
}

/** History, as a function of its state. */
@Composable
internal fun HistoryScreen(
    state: HistoryUiState,
    onOpenMedia: (String) -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Started again by each "Try again": a retry that works takes that button
    // away, and the content then has the remote to place.
    var retries by remember { mutableIntStateOf(0) }
    val opening = key(retries) { rememberEntryFocus() }
    when {
        state.entries.isNotEmpty() -> {
            val listState = rememberLazyListState()
            val shouldLoadMore by remember(listState, state.entries.size) {
                derivedStateOf {
                    val last =
                        listState.layoutInfo.visibleItemsInfo
                            .lastOrNull()
                            ?.index
                            ?: return@derivedStateOf false
                    last >= state.entries.size - PREFETCH_DISTANCE
                }
            }
            LaunchedEffect(listState, state.entries.size) {
                snapshotFlow { shouldLoadMore }
                    .distinctUntilChanged()
                    .filter { it && state.hasMore }
                    .collect { onLoadMore() }
            }

            LazyColumn(
                state = listState,
                modifier = modifier.fillMaxSize().entryFocus(opening),
                contentPadding = listContentPadding(PaddingValues(vertical = BeamSpacing.Small)),
            ) {
                items(state.entries, key = { "${it.fileId}-${it.updatedAtUnix}" }) { entry ->
                    HistoryRow(entry = entry, onClick = { onOpenMedia(entry.mediaId) })
                }
            }
        }

        state.isLoading -> {
            BeamLoading(modifier)
        }

        state.error != null -> {
            BeamErrorState(
                message = state.error.asString(),
                onRetry = {
                    retries++
                    onRetry()
                },
                modifier = modifier.clearOfNavigationBar().entryFocus(opening),
            )
        }

        else -> {
            BeamEmptyState(
                title = stringResource(R.string.history_empty_title),
                description = stringResource(R.string.history_empty_description),
                modifier = modifier.clearOfNavigationBar(),
            )
        }
    }
}

@Composable
private fun HistoryRow(
    entry: HistoryEntry,
    onClick: () -> Unit,
) {
    ListItem(
        headlineContent = {
            Text(entry.media?.title ?: entry.episode?.title ?: stringResource(R.string.history_unknown_title))
        },
        supportingContent = {
            Text(entry.statusLine().asString())
            entry.progressFraction?.takeIf { !entry.completed }?.let { fraction ->
                WatchProgressBar(
                    progress = fraction.toFloat(),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        leadingContent = {
            Box(modifier = Modifier.width(BeamSizes.PosterWidth / 2)) {
                Artwork(
                    url = entry.media?.posterUrl ?: entry.episode?.thumbnailUrl,
                    aspectRatio = BeamSizes.PosterAspectRatio,
                )
            }
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .remotePlace()
                .clickable(onClick = onClick),
    )
}

/** "Finished · 3 March", or "22 minutes left · 3 March". */
internal fun HistoryEntry.statusLine(): UiText {
    val watched = DateFormat.getDateInstance().format(Date(updatedAtUnix * MILLIS_PER_SECOND))
    val progress =
        when {
            completed -> uiText(R.string.history_status_finished)

            // Without a duration there is no time left to state.
            durationSecs == null -> uiText(R.string.history_status_in_progress)

            else -> Format.remaining(positionSecs, durationSecs)
        }
    return UiText.Joined(listOf(progress, watched.verbatim()), separator = " · ")
}

private const val MILLIS_PER_SECOND = 1_000L
private const val PREFETCH_DISTANCE = 8
