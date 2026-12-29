package dev.beam.android.feature.explore

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ui.PosterCard
import uniffi.beam_client_core.CollectionSummary
import javax.inject.Inject

/** The collections the viewer's films are in, by name. */
@HiltViewModel
public class CollectionsViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
    ) : PagedListViewModel<CollectionSummary>(CollectionSummary::id) {
        init {
            reload()
        }

        override suspend fun page(after: String?): ListPage<CollectionSummary> =
            catalog.collections(PAGE_SIZE, after).let { ListPage(it.items, it.endCursor, it.hasNextPage) }

        private companion object {
            const val PAGE_SIZE: UInt = 40u
        }
    }

/** Every collection, wired to its view model. */
@Composable
public fun CollectionsRoute(
    onOpenCollection: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: CollectionsViewModel = hiltViewModel(),
) {
    val state by viewModel.list.collectAsStateWithLifecycle()
    CollectionsScreen(
        state = state,
        onOpenCollection = onOpenCollection,
        onLoadMore = viewModel::loadMore,
        onRetry = viewModel::reload,
        modifier = modifier,
    )
}

/** Every collection, as a function of its state. */
@Composable
internal fun CollectionsScreen(
    state: PagedListState<CollectionSummary>,
    onOpenCollection: (String) -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize()) {
        SectionHeader(title = stringResource(R.string.collections_title))
        PagedPosterGrid(
            state = state,
            idOf = CollectionSummary::id,
            emptyTitle = stringResource(R.string.collections_empty_title),
            emptyDescription = stringResource(R.string.collections_empty_description),
            onLoadMore = onLoadMore,
            onRetry = onRetry,
        ) { collection ->
            val films = collection.movieCount.toInt()
            PosterCard(
                name = collection.name,
                details = pluralStringResource(R.plurals.collections_films, films, films),
                artworkUrl = collection.posterUrl,
                onClick = { onOpenCollection(collection.id) },
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}
