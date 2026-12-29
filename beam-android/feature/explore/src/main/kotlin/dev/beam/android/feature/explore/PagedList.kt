package dev.beam.android.feature.explore

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.beam.android.core.ffi.newIn
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.UiText
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.CursorPager

/** A list fetched a page at a time, as far as it has been. */
public data class PagedListState<T>(
    /** The rows loaded so far, across every page fetched. */
    val items: List<T> = emptyList(),
    /** Whether the first page is in flight. */
    val isLoading: Boolean = false,
    /** Whether a further page is in flight. */
    val isLoadingMore: Boolean = false,
    /** Whether the server says there is more to fetch. */
    val hasMore: Boolean = false,
    /** Why the last attempt failed. */
    val error: UiText? = null,
)

/** One page of a [PagedListViewModel]'s list. */
public class ListPage<T>(
    /** The rows on it. */
    public val items: List<T>,
    /** The cursor the next page follows. */
    public val endCursor: String?,
    /** Whether there is a next page. */
    public val hasNextPage: Boolean,
)

/**
 * A list fetched a page at a time under the core's cursor rules: a page
 * without a cursor keeps the position, and a row the shifting list repeats on
 * a later page is listed once.
 *
 * @param idOf what tells one row from another.
 */
public abstract class PagedListViewModel<T>(
    private val idOf: (T) -> String,
) : ViewModel() {
    private val mutableList = MutableStateFlow(PagedListState<T>())
    public val list: StateFlow<PagedListState<T>> = mutableList.asStateFlow()

    private val pager = CursorPager()
    private var inFlight: Job? = null

    init {
        addCloseable(pager)
    }

    /** The page after [after], or the first. */
    protected abstract suspend fun page(after: String?): ListPage<T>

    /** Fetch the first page again; what is loaded stays until it comes. */
    public fun reload() {
        inFlight?.cancel()
        pager.reset()
        pager.beginRequest()
        mutableList.update { it.copy(isLoading = true, isLoadingMore = false, error = null) }
        inFlight = viewModelScope.launch { fetch(replacing = true) }
    }

    /** Fetch the next page, if there is one. */
    public fun loadMore() {
        val current = mutableList.value
        if (!current.hasMore || current.isLoading || !pager.beginRequest()) return
        mutableList.update { it.copy(isLoadingMore = true) }
        inFlight = viewModelScope.launch { fetch(replacing = false) }
    }

    private suspend fun fetch(replacing: Boolean) {
        try {
            val page = page(pager.cursor())
            val advance = pager.completeRequest(page.items.map(idOf), page.endCursor, page.hasNextPage)
            val fresh = page.items.newIn(advance, idOf)
            mutableList.update {
                PagedListState(items = if (replacing) fresh else it.items + fresh, hasMore = advance.hasNextPage)
            }
        } catch (failure: BeamException) {
            pager.failRequest()
            mutableList.update {
                it.copy(
                    // The rows of the search before are not this one's.
                    items = if (replacing) emptyList() else it.items,
                    isLoading = false,
                    isLoadingMore = false,
                    error = failure.toFailure().message,
                )
            }
        }
    }
}
