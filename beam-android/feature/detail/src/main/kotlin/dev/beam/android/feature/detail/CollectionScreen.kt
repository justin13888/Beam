package dev.beam.android.feature.detail

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.ui.MediaCard
import dev.beam.android.core.ui.PosterGrid
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus
import uniffi.beam_client_core.CollectionDetail
import javax.inject.Inject

/** One collection's films. */
@HiltViewModel
public class CollectionViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
        savedStateHandle: SavedStateHandle,
    ) : LinkedPageViewModel<CollectionDetail>(R.string.collection_not_found) {
        private val collectionId: String =
            requireNotNull(savedStateHandle["collectionId"]) { "the collection screen needs a collectionId" }

        init {
            refresh()
        }

        override suspend fun load(): CollectionDetail = catalog.collection(collectionId)
    }

/** One collection's page, wired to its view model. */
@Composable
public fun CollectionRoute(
    onOpenMedia: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: CollectionViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    CollectionScreen(state, onOpenMedia, onRetry = viewModel::refresh, modifier)
}

/** One collection's page: its films, in release order, as the server lists them. */
@Composable
internal fun CollectionScreen(
    state: LoadState<CollectionDetail>,
    onOpenMedia: (String) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    LinkedPage(state, onRetry, modifier) { collection ->
        PosterGrid(modifier = Modifier.entryFocus(rememberEntryFocus())) {
            collection.backdropUrl?.let { backdrop ->
                item(key = "backdrop", span = { GridItemSpan(maxLineSpan) }) {
                    Artwork(url = backdrop, aspectRatio = BeamSizes.ThumbnailAspectRatio)
                }
            }
            item(key = "heading", span = { GridItemSpan(maxLineSpan) }) {
                SectionHeader(title = collection.name)
            }
            items(collection.movies, key = { it.id }) { film ->
                MediaCard(
                    media = film,
                    onClick = { onOpenMedia(film.id) },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}
