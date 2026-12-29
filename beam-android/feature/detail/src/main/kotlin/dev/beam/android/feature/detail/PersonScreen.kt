package dev.beam.android.feature.detail

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.ui.PosterCard
import dev.beam.android.core.ui.PosterGrid
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.rememberEntryFocus
import uniffi.beam_client_core.CreditedTitle
import uniffi.beam_client_core.PersonDetail
import javax.inject.Inject

/** One person, and what they are credited on. */
@HiltViewModel
public class PersonViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
        savedStateHandle: SavedStateHandle,
    ) : LinkedPageViewModel<PersonDetail>(R.string.person_not_found) {
        private val personId: String =
            requireNotNull(savedStateHandle["personId"]) { "the person screen needs a personId" }

        init {
            refresh()
        }

        override suspend fun load(): PersonDetail = catalog.person(personId)
    }

/** One person's page, wired to its view model. */
@Composable
public fun PersonRoute(
    onOpenMedia: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: PersonViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    PersonScreen(state, onOpenMedia, onRetry = viewModel::refresh, modifier)
}

/** One person's page: the titles they are in the cast of, then in the crew of. */
@Composable
internal fun PersonScreen(
    state: LoadState<PersonDetail>,
    onOpenMedia: (String) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    LinkedPage(state, onRetry, modifier) { person ->
        PosterGrid(modifier = Modifier.entryFocus(rememberEntryFocus())) {
            item(key = "heading", span = { GridItemSpan(maxLineSpan) }) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Artwork(
                        url = person.profileUrl,
                        modifier = Modifier.width(BeamSizes.PosterWidth),
                        fallbackIcon = Icons.Rounded.Person,
                    )
                    Text(
                        text = person.name,
                        style = MaterialTheme.typography.headlineSmall,
                        modifier = Modifier.weight(1f).semantics { heading() },
                    )
                }
            }
            titles("cast", R.string.detail_cast, person.cast, onOpenMedia)
            titles("crew", R.string.detail_crew, person.crew, onOpenMedia)
        }
    }
}

private fun LazyGridScope.titles(
    section: String,
    heading: Int,
    titles: List<CreditedTitle>,
    onOpenMedia: (String) -> Unit,
) {
    if (titles.isEmpty()) return
    item(key = section, span = { GridItemSpan(maxLineSpan) }) {
        SectionHeader(title = stringResource(heading))
    }
    // Someone in both the cast and the crew of a title has it in each.
    items(titles, key = { "$section ${it.id}" }) { title ->
        PosterCard(
            name = title.title,
            details = listOfNotNull(title.year?.toString(), title.roles.joinToString().ifEmpty { null }).joinMetadata(),
            artworkUrl = title.posterUrl,
            onClick = { onOpenMedia(title.id) },
            modifier = Modifier.fillMaxWidth(),
        )
    }
}
