package dev.beam.android.feature.explore

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Person
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ui.PosterCard
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import uniffi.beam_client_core.PersonSummary
import javax.inject.Inject

/** The people the viewer's titles credit, by name, and the search that narrows them. */
@OptIn(FlowPreview::class)
@HiltViewModel
public class PeopleViewModel
    @Inject
    constructor(
        private val catalog: CatalogRepository,
    ) : PagedListViewModel<PersonSummary>(PersonSummary::id) {
        private val mutableQuery = MutableStateFlow("")

        /** What the viewer has typed. */
        public val query: StateFlow<String> = mutableQuery.asStateFlow()

        // The search the rows answer, which a further page stays within while
        // another is being typed.
        private var searched: String? = null

        init {
            reload()
            viewModelScope.launch {
                // The first is the empty query just loaded.
                mutableQuery.drop(1).debounce(SEARCH_DEBOUNCE_MS).collect { reload() }
            }
        }

        /** The viewer typed in the search field. */
        public fun onQueryChange(value: String) {
            mutableQuery.value = value
        }

        override suspend fun page(after: String?): ListPage<PersonSummary> {
            if (after == null) searched = query.value.trim().takeIf(String::isNotEmpty)
            return catalog
                .people(searched, PAGE_SIZE, after)
                .let { ListPage(it.items, it.endCursor, it.hasNextPage) }
        }

        private companion object {
            const val PAGE_SIZE: UInt = 40u
        }
    }

/** People search, wired to its view model. */
@Composable
public fun PeopleRoute(
    onOpenPerson: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: PeopleViewModel = hiltViewModel(),
) {
    val query by viewModel.query.collectAsStateWithLifecycle()
    val state by viewModel.list.collectAsStateWithLifecycle()
    PeopleScreen(
        query = query,
        state = state,
        onQueryChange = viewModel::onQueryChange,
        onOpenPerson = onOpenPerson,
        onLoadMore = viewModel::loadMore,
        onRetry = viewModel::reload,
        modifier = modifier,
    )
}

/** People search, as a function of its state. */
@Composable
internal fun PeopleScreen(
    query: String,
    state: PagedListState<PersonSummary>,
    onQueryChange: (String) -> Unit,
    onOpenPerson: (String) -> Unit,
    onLoadMore: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val isSearch = query.isNotBlank()
    Column(modifier = modifier.fillMaxSize()) {
        SectionHeader(title = stringResource(R.string.people_title))
        SearchField(
            query = query,
            onQueryChange = onQueryChange,
            placeholder = stringResource(R.string.people_search_placeholder),
        )
        PagedPosterGrid(
            state = state,
            idOf = PersonSummary::id,
            emptyTitle =
                stringResource(if (isSearch) R.string.people_no_matches_title else R.string.people_empty_title),
            emptyDescription =
                stringResource(
                    if (isSearch) R.string.people_no_matches_description else R.string.people_empty_description,
                ),
            onLoadMore = onLoadMore,
            onRetry = onRetry,
        ) { person ->
            PosterCard(
                name = person.name,
                details = "",
                artworkUrl = person.profileUrl,
                onClick = { onOpenPerson(person.id) },
                modifier = Modifier.fillMaxWidth(),
                fallbackIcon = Icons.Rounded.Person,
            )
        }
    }
}
