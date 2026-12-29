package dev.beam.android.core.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Density
import androidx.window.core.layout.WindowSizeClass
import androidx.window.core.layout.computeWindowSizeClass
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.LocalIsTelevision
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import uniffi.beam_client_core.MediaSummary
import androidx.compose.foundation.lazy.grid.items as gridItems

/** A horizontally-scrolling row of catalog tiles. */
@Composable
public fun MediaRow(
    items: List<MediaSummary>,
    onItemClick: (MediaSummary) -> Unit,
    modifier: Modifier = Modifier,
) {
    LazyRow(
        modifier = modifier.remoteRow(),
        contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
        horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Compact),
    ) {
        items(items = items, key = { it.id }) { media ->
            MediaCard(
                media = media,
                onClick = { onItemClick(media) },
                modifier = Modifier.width(BeamSizes.PosterWidth),
            )
        }
    }
}

/**
 * The catalog grid.
 *
 * Columns are counted by the width class of the room the grid is given --
 * [mediaGridColumns] -- so a phone, an unfolded foldable and a tablet each get
 * a deliberate number of columns rather than the same posters stretched, or as
 * many minimum-width ones as happen to fit. A television gets those: its window
 * is as wide as a tablet's and much shorter, and the size classes' columns
 * would put little more than one row on it.
 *
 * @param onLoadMore called once when the end comes into view. Paging is driven
 *   from scroll position rather than from an "end of list" item so the next
 *   page is already arriving by the time the user reaches it.
 */
@Composable
public fun MediaGrid(
    items: List<MediaSummary>,
    onItemClick: (MediaSummary) -> Unit,
    modifier: Modifier = Modifier,
    state: LazyGridState = rememberLazyGridState(),
    onLoadMore: (() -> Unit)? = null,
    contentPadding: PaddingValues = listContentPadding(PaddingValues(BeamSpacing.Medium)),
) {
    PosterGrid(modifier, state, itemCount = items.size, onLoadMore, contentPadding) {
        gridItems(items = items, key = { it.id }) { media ->
            MediaCard(
                media = media,
                onClick = { onItemClick(media) },
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/**
 * [MediaGrid]'s layout and paging, for tiles of any kind and headings between
 * them.
 *
 * @param itemCount how many items [content] lays out, which paging is measured
 *   against; needed only with [onLoadMore].
 */
@Composable
public fun PosterGrid(
    modifier: Modifier = Modifier,
    state: LazyGridState = rememberLazyGridState(),
    itemCount: Int = 0,
    onLoadMore: (() -> Unit)? = null,
    contentPadding: PaddingValues = listContentPadding(PaddingValues(BeamSpacing.Medium)),
    content: LazyGridScope.() -> Unit,
) {
    if (onLoadMore != null) {
        val shouldLoadMore by remember(state, itemCount) {
            derivedStateOf {
                val last =
                    state.layoutInfo.visibleItemsInfo
                        .lastOrNull()
                        ?.index ?: return@derivedStateOf false
                // Two rows of slack, so the request is in flight before the
                // user can see that there is nothing below.
                last >= itemCount - PrefetchDistance
            }
        }
        LaunchedEffect(state, itemCount) {
            snapshotFlow { shouldLoadMore }
                .distinctUntilChanged()
                .filter { it }
                .collect { onLoadMore() }
        }
    }

    LazyVerticalGrid(
        columns = if (LocalIsTelevision.current) TelevisionColumns else SizeClassColumns,
        modifier = modifier,
        state = state,
        contentPadding = contentPadding,
        horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Compact),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
        content = content,
    )
}

private val TelevisionColumns = GridCells.Adaptive(BeamSizes.GridPosterMinWidth)

private const val PrefetchDistance = 8

/**
 * How many columns the catalog grid lays out across [widthDp] of room, with
 * [spacingDp] between columns.
 *
 * The count is chosen by the width class of that room, not of the window: in
 * a two-pane layout the grid is given half an expanded window, and counting by
 * the window would squeeze an expanded window's columns into a medium pane.
 * It is then capped so no poster falls below [BeamSizes.GridPosterMinWidth],
 * which is what keeps a narrow split-screen window legible, and never drops
 * below one.
 */
internal fun mediaGridColumns(
    widthDp: Float,
    spacingDp: Float,
): Int {
    val sizeClass = WindowSizeClass.BREAKPOINTS_V2.computeWindowSizeClass(widthDp.coerceAtLeast(0f), 0f)
    val byClass =
        when {
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXTRA_LARGE_LOWER_BOUND) -> 8
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_LARGE_LOWER_BOUND) -> 6
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND) -> 5
            sizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND) -> 3
            else -> 2
        }
    val minTile = BeamSizes.GridPosterMinWidth.value
    val fitting = ((widthDp + spacingDp) / (minTile + spacingDp)).toInt()
    return byClass.coerceAtMost(fitting).coerceAtLeast(1)
}

/**
 * [mediaGridColumns], measured against the width the grid is actually laid out
 * in, with the room left after the spacing shared out as [GridCells.Fixed]
 * shares it: evenly, the remainder going to the leading columns.
 */
private object SizeClassColumns : GridCells {
    override fun Density.calculateCrossAxisCellSizes(
        availableSize: Int,
        spacing: Int,
    ): List<Int> {
        val count = mediaGridColumns(widthDp = availableSize.toDp().value, spacingDp = spacing.toDp().value)
        val room = (availableSize - spacing * (count - 1)).coerceAtLeast(0)
        val base = room / count
        val remainder = room % count
        return List(count) { index -> base + if (index < remainder) 1 else 0 }
    }
}
