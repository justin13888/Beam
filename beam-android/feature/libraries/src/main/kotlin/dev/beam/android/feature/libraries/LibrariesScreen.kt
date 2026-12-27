package dev.beam.android.feature.libraries

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.LibraryBooks
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamInlineProgress
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.pluralText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.remotePlace
import uniffi.beam_client_core.LibrarySummary

/** Libraries, wired to its view model. */
@Composable
public fun LibrariesRoute(
    onOpenLibrary: (String) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: LibrariesViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    LibrariesScreen(
        state = state,
        onOpenLibrary = onOpenLibrary,
        onRetry = viewModel::refresh,
        modifier = modifier,
    )
}

/** Libraries, as a function of its state. */
@Composable
internal fun LibrariesScreen(
    state: LoadState<List<LibrarySummary>>,
    onOpenLibrary: (String) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val libraries = state.valueOrNull
    // Started again by each "Try again": a retry that works takes that button
    // away, and the content then has the remote to place.
    var retries by remember { mutableIntStateOf(0) }
    val entry = key(retries) { rememberEntryFocus() }

    when {
        !libraries.isNullOrEmpty() -> {
            LazyColumn(
                modifier = modifier.fillMaxSize().entryFocus(entry),
                contentPadding = listContentPadding(PaddingValues(vertical = BeamSpacing.Small)),
            ) {
                items(libraries, key = { it.id }) { library ->
                    ListItem(
                        headlineContent = { Text(library.name) },
                        supportingContent = { Text(library.summaryLine().asString()) },
                        leadingContent = {
                            Icon(Icons.Rounded.LibraryBooks, contentDescription = null)
                        },
                        trailingContent = {
                            // A scan that started and has not finished is still
                            // running, and the file count is mid-flight -- so the
                            // indicator is the honest thing to show beside it.
                            if (library.isScanning) {
                                BeamInlineProgress()
                            }
                        },
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .remotePlace()
                                .clickable { onOpenLibrary(library.id) },
                    )
                }
            }
        }

        state is LoadState.Failure -> {
            BeamErrorState(
                message = state.message.asString(),
                onRetry =
                    {
                        retries++
                        onRetry()
                    }.takeIf { state.retryable },
                modifier = modifier.clearOfNavigationBar().entryFocus(entry),
            )
        }

        state is LoadState.Loading || state is LoadState.Idle -> {
            BeamLoading(modifier)
        }

        else -> {
            BeamEmptyState(
                title = stringResource(R.string.libraries_empty_title),
                description = stringResource(R.string.libraries_empty_description),
                modifier = modifier.clearOfNavigationBar(),
            )
        }
    }
}

/** Whether a scan is in flight: started, with no finish recorded. */
internal val LibrarySummary.isScanning: Boolean
    get() = lastScanStartedAtUnix != null && lastScanFinishedAtUnix == null

/** "128 files", or an explicit statement that there are none. */
internal fun LibrarySummary.summaryLine(): UiText =
    when {
        isScanning -> uiText(R.string.libraries_summary_scanning)

        size == 0u -> uiText(R.string.libraries_summary_empty)

        // Saturated: a count past Int.MAX_VALUE still reads as many files.
        else -> pluralText(R.plurals.libraries_summary_files, size.coerceAtMost(Int.MAX_VALUE.toUInt()).toInt())
    }
