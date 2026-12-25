package dev.beam.android.feature.downloads

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.listContentPadding
import uniffi.beam_client_core.DownloadRecord
import uniffi.beam_client_core.DownloadState
import java.io.File

/** Downloads, wired to its view model. */
@Composable
public fun DownloadsRoute(
    onPlay: (PlaybackRequest) -> Unit,
    modifier: Modifier = Modifier,
    viewModel: DownloadsViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    DownloadsScreen(
        state = state,
        onPlay = { record -> viewModel.play(record, onPlay) },
        onPause = viewModel::pause,
        onResume = viewModel::resume,
        onRemove = viewModel::remove,
        onRemoveAll = viewModel::removeAll,
        modifier = modifier,
    )
}

/** Downloads, as a function of its state. */
@Composable
internal fun DownloadsScreen(
    state: DownloadsUiState,
    onPlay: (DownloadRecord) -> Unit,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onRemove: (String) -> Unit,
    onRemoveAll: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (state.isDemo) {
        BeamEmptyState(
            title = stringResource(R.string.downloads_demo_title),
            description = stringResource(R.string.downloads_demo_description),
            modifier = modifier.verticalScroll(rememberScrollState()).clearOfNavigationBar(),
        )
        return
    }

    var confirmingRemoveAll by remember { mutableStateOf(false) }
    if (confirmingRemoveAll) {
        RemoveAllDialog(
            onConfirm = {
                confirmingRemoveAll = false
                onRemoveAll()
            },
            onDismiss = { confirmingRemoveAll = false },
        )
    }

    if (state.isEmpty) {
        // Offered with nothing listed too: a download whose record this build
        // cannot read still holds its files, is not in the list, and has no
        // other way to be deleted. Below the empty state rather than as its
        // action, whose filled button would make deleting the screen's
        // main invitation. Scrolls, so a large font on a short window can still
        // reach the button.
        Column(modifier = modifier.verticalScroll(rememberScrollState()).clearOfNavigationBar()) {
            BeamEmptyState(
                title = stringResource(R.string.downloads_empty_title),
                description = stringResource(R.string.downloads_empty_description),
            )
            RemoveAllButton(onClick = { confirmingRemoveAll = true })
        }
        return
    }

    val inProgressTitle = stringResource(R.string.downloads_section_in_progress)
    val failedTitle = stringResource(R.string.downloads_section_failed)
    val downloadedTitle = stringResource(R.string.downloads_section_downloaded)
    LazyColumn(
        modifier = modifier.fillMaxSize(),
        contentPadding = listContentPadding(PaddingValues(vertical = BeamSpacing.Small)),
    ) {
        section("in-progress", inProgressTitle, state.inProgress, onPlay, onPause, onResume, onRemove)
        section("failed", failedTitle, state.failed, onPlay, onPause, onResume, onRemove)
        section("downloaded", downloadedTitle, state.completed, onPlay, onPause, onResume, onRemove)
        item(key = "remove-all") { RemoveAllButton(onClick = { confirmingRemoveAll = true }) }
    }
}

@Composable
private fun RemoveAllButton(onClick: () -> Unit) {
    Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        TextButton(onClick = onClick) { Text(stringResource(R.string.downloads_delete_all)) }
    }
}

/** Asks before deleting every download, since it cannot be undone. */
@Composable
private fun RemoveAllDialog(
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.downloads_delete_all_title)) },
        // Scrolls, so a large font on a short window can still reach the end.
        text = {
            Text(
                stringResource(R.string.downloads_delete_all_body),
                modifier = Modifier.verticalScroll(rememberScrollState()),
            )
        },
        confirmButton = {
            TextButton(onClick = onConfirm) { Text(stringResource(R.string.downloads_delete_all_confirm)) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.downloads_cancel)) }
        },
    )
}

private fun LazyListScope.section(
    key: String,
    title: String,
    records: List<DownloadRecord>,
    onPlay: (DownloadRecord) -> Unit,
    onPause: (String) -> Unit,
    onResume: (String) -> Unit,
    onRemove: (String) -> Unit,
) {
    if (records.isEmpty()) return
    item(key = "$key-header") { SectionHeader(title = title) }
    items(records, key = { it.fileId }) { record ->
        DownloadRow(
            record = record,
            onPlay = { onPlay(record) },
            onPause = { onPause(record.fileId) },
            onResume = { onResume(record.fileId) },
            onRemove = { onRemove(record.fileId) },
        )
    }
}

@Composable
private fun DownloadRow(
    record: DownloadRecord,
    onPlay: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onRemove: () -> Unit,
) {
    ListItem(
        // Rendered from the copy kept on disk at enqueue time, so it still
        // shows with no network -- see DownloadArtwork.
        leadingContent = {
            Artwork(url = record.artworkUri(), modifier = Modifier.width(BeamSizes.ListPosterWidth))
        },
        headlineContent = { Text(record.title) },
        supportingContent = {
            Text(record.statusLine().asString())
            val progress = record.progress
            if (record.state == DownloadState.DOWNLOADING) {
                if (progress != null) {
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .padding(top = BeamSpacing.Tiny),
                    )
                } else {
                    // The total is not known yet, so an indeterminate bar is
                    // the only honest one to draw.
                    LinearProgressIndicator(
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .padding(top = BeamSpacing.Tiny),
                    )
                }
            }
        },
        trailingContent = {
            when (record.state) {
                DownloadState.DOWNLOADING, DownloadState.QUEUED -> {
                    IconButton(onClick = onPause) {
                        Icon(
                            Icons.Rounded.Pause,
                            contentDescription = stringResource(R.string.downloads_pause, record.title),
                        )
                    }
                }

                DownloadState.PAUSED, DownloadState.FAILED, DownloadState.WAITING_FOR_NETWORK -> {
                    IconButton(onClick = onResume) {
                        Icon(
                            Icons.Rounded.PlayArrow,
                            contentDescription = stringResource(R.string.downloads_resume, record.title),
                        )
                    }
                }

                DownloadState.COMPLETED -> {
                    IconButton(onClick = onRemove) {
                        Icon(
                            Icons.Rounded.Delete,
                            contentDescription = stringResource(R.string.downloads_delete, record.title),
                        )
                    }
                }
            }
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .then(
                    if (record.state == DownloadState.COMPLETED) Modifier.clickable(onClick = onPlay) else Modifier,
                ),
    )
}

/** "1.2 GB of 4.0 GB", or why it stopped. */
internal fun DownloadRecord.statusLine(): UiText =
    when (state) {
        DownloadState.COMPLETED -> {
            Format.fileSize(totalBytes ?: downloadedBytes).verbatim()
        }

        DownloadState.FAILED -> {
            // The recorded reason is already phrased for the viewer where it
            // was written; only its absence is this screen's to word.
            failureMessage?.verbatim() ?: uiText(R.string.downloads_status_failed)
        }

        DownloadState.WAITING_FOR_NETWORK -> {
            uiText(R.string.downloads_status_waiting_for_wifi)
        }

        DownloadState.PAUSED -> {
            uiText(R.string.downloads_status_paused, Format.fileSize(downloadedBytes))
        }

        DownloadState.QUEUED -> {
            uiText(R.string.downloads_status_queued)
        }

        DownloadState.DOWNLOADING -> {
            val total = totalBytes
            if (total != null) {
                uiText(R.string.downloads_status_progress, Format.fileSize(downloadedBytes), Format.fileSize(total))
            } else {
                Format.fileSize(downloadedBytes).verbatim()
            }
        }
    }

/**
 * The poster kept on disk, as a `file:` URI the image loader reads with no
 * network; `null` when the download has none, so the placeholder shows.
 */
internal fun DownloadRecord.artworkUri(): String? = artworkPath?.let { File(it).toURI().toString() }
