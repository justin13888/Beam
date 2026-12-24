package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Card
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamTextStyles
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.listContentPadding
import uniffi.beam_client_core.LibraryTelemetryPreview
import uniffi.beam_client_core.NamedCount

/**
 * The anonymous library report the server would send, as ranges and as the
 * exact bytes on the wire, and whether and where it goes.
 */
@Composable
internal fun LibraryTelemetryScreen(
    state: LoadState<LibraryTelemetryPreview>,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize()) {
        PageHeader(
            title = stringResource(R.string.admin_page_library_telemetry),
            onBack = onBack,
            onRefresh = onRefresh,
        )
        val preview = state.valueOrNull
        when {
            preview != null -> {
                if (state is LoadState.Loading) LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                LazyColumn(contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge))) {
                    if (state is LoadState.Failure) {
                        item(key = "error") { ListItem(headlineContent = { Text(state.message.asString()) }) }
                    }
                    previewSections(preview)
                }
            }

            state is LoadState.Failure -> {
                BeamErrorState(
                    message = state.message.asString(),
                    onRetry =
                        onRefresh.takeIf {
                            state.retryable
                        },
                    modifier = Modifier.clearOfNavigationBar(),
                )
            }

            else -> {
                BeamLoading()
            }
        }
    }
}

private fun LazyListScope.previewSections(preview: LibraryTelemetryPreview) {
    val report = preview.report
    item(key = "destination") {
        ListItem(
            headlineContent = { Text(preview.destinationSummary().asString()) },
            supportingContent = {
                Text(
                    listOfNotNull(
                        stringResource(R.string.admin_library_telemetry_ranges_note),
                        preview.lastSentAtUnix?.let {
                            stringResource(R.string.admin_library_telemetry_last_sent, formatUnix(it))
                        },
                        preview.nextSendAtUnix?.let {
                            stringResource(R.string.admin_library_telemetry_next_due, formatUnix(it))
                        },
                    ).joinToString(" "),
                )
            },
        )
    }

    item(key = "report-header") {
        SectionHeader(title = stringResource(R.string.admin_library_telemetry_report_for, report.generatedOn))
    }
    rangeRow("libraries", R.string.admin_library_telemetry_libraries, report.libraries.label())
    rangeRow("movies", R.string.admin_library_telemetry_movies, report.movies.label())
    rangeRow("shows", R.string.admin_library_telemetry_shows, report.shows.label())
    rangeRow("seasons", R.string.admin_library_telemetry_seasons, report.seasons.label())
    rangeRow("episodes", R.string.admin_library_telemetry_episodes, report.episodes.label())
    rangeRow("movie-files", R.string.admin_library_telemetry_movie_files, report.movieFiles.label())
    rangeRow("episode-files", R.string.admin_library_telemetry_episode_files, report.episodeFiles.label())
    rangeRow(
        "unclassified-files",
        R.string.admin_library_telemetry_unclassified_files,
        report.unclassifiedFiles.label(),
    )
    rangeRow("total-size", R.string.admin_library_telemetry_total_size, report.totalSize.label())
    namedCounts("containers", R.string.admin_library_telemetry_containers, report.containers)
    namedCounts("video-codecs", R.string.admin_library_telemetry_video_codecs, report.videoCodecs)
    namedCounts("audio-codecs", R.string.admin_library_telemetry_audio_codecs, report.audioCodecs)
    namedCounts("subtitle-codecs", R.string.admin_library_telemetry_subtitle_codecs, report.subtitleCodecs)
    if (report.fileSizes.isNotEmpty()) {
        item(key = "sizes-header") {
            SectionHeader(title = stringResource(R.string.admin_library_telemetry_file_sizes))
        }
        report.fileSizes.forEach { size ->
            item(key = "size-${size.range.name}") {
                ListItem(
                    headlineContent = { Text(stringResource(size.range.label())) },
                    trailingContent = { Text(stringResource(size.count.label())) },
                )
            }
        }
    }

    item(key = "payload-header") {
        SectionHeader(title = stringResource(R.string.admin_library_telemetry_payload, preview.contentType))
    }
    item(key = "payload") {
        Card(modifier = Modifier.fillMaxWidth().padding(horizontal = BeamSpacing.Medium)) {
            SelectionContainer {
                Text(
                    text = preview.payload,
                    style = BeamTextStyles.Code,
                    modifier = Modifier.padding(BeamSpacing.Compact),
                )
            }
        }
    }
}

/** One measure of the report and the range it falls in. */
private fun LazyListScope.rangeRow(
    key: String,
    @StringRes label: Int,
    @StringRes range: Int,
) {
    item(key = "range-$key") {
        ListItem(
            headlineContent = { Text(stringResource(label)) },
            trailingContent = { Text(stringResource(range)) },
        )
    }
}

/** A titled list of names -- codecs, containers -- each with the range of its count. */
private fun LazyListScope.namedCounts(
    key: String,
    @StringRes title: Int,
    counts: List<NamedCount>,
) {
    if (counts.isEmpty()) return
    item(key = "$key-header") { SectionHeader(title = stringResource(title)) }
    counts.forEach { count ->
        item(key = "$key-${count.name}") {
            ListItem(
                headlineContent = { Text(count.name) },
                trailingContent = { Text(stringResource(count.count.label())) },
            )
        }
    }
}
