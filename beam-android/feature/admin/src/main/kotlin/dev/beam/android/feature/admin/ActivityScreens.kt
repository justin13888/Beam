package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamTextStyles
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.listContentPadding
import uniffi.beam_client_core.AdminEvent
import uniffi.beam_client_core.AdminLogEntry
import uniffi.beam_client_core.EventCategory
import uniffi.beam_client_core.LogLevel
import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.time.format.FormatStyle

/** The operational log, newest first, a page at a time. */
@Composable
internal fun LogsScreen(
    state: PagedUiState<AdminLogEntry>,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize()) {
        PageHeader(title = stringResource(R.string.admin_page_logs), onBack = onBack, onRefresh = onRefresh)
        PagedList(
            state = state,
            empty = stringResource(R.string.admin_logs_empty),
            key = AdminLogEntry::id,
            onRetry = onRefresh,
            onLoadMore = onLoadMore,
        ) { entry ->
            ListItem(
                overlineContent = {
                    Text(
                        listOf(
                            stringResource(levelLabel(entry.level)),
                            entry.category,
                            loggedAt(entry.createdAt),
                        ).joinMetadata(),
                    )
                },
                headlineContent = { Text(entry.message) },
                supportingContent =
                    entry.details?.let { details ->
                        { Text(details, style = BeamTextStyles.Code) }
                    },
            )
        }
    }
}

/** The server's recent events, newest first. */
@Composable
internal fun EventsScreen(
    state: AdminEventsUiState,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize()) {
        PageHeader(title = stringResource(R.string.admin_page_events), onBack = onBack, onRefresh = onRefresh)
        if (state.isLoading) LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
        when {
            state.events.isEmpty() && state.error != null -> {
                BeamErrorState(
                    message = state.error.asString(),
                    onRetry = onRefresh,
                    modifier = Modifier.clearOfNavigationBar(),
                )
            }

            state.events.isEmpty() && !state.isLoading -> {
                BeamEmptyState(
                    title = stringResource(R.string.admin_events_empty_title),
                    description = stringResource(R.string.admin_events_empty_body),
                    modifier = Modifier.clearOfNavigationBar(),
                )
            }

            else -> {
                LazyColumn(contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge))) {
                    state.error?.let { error ->
                        item(key = "error") { ListItem(headlineContent = { Text(error.asString()) }) }
                    }
                    items(state.events, key = { it.id }) { event -> EventRow(event) }
                }
            }
        }
    }
}

@Composable
private fun EventRow(event: AdminEvent) {
    val source =
        when (event.category) {
            EventCategory.LIBRARY_SCAN -> event.libraryName ?: stringResource(R.string.admin_event_source_library_scan)
            EventCategory.SYSTEM -> stringResource(R.string.admin_event_source_server)
        }
    ListItem(
        overlineContent = {
            Text(
                listOf(stringResource(levelLabel(event.level)), source, formatUnix(event.timestampUnix))
                    .joinMetadata(),
            )
        },
        headlineContent = { Text(event.message) },
    )
}

/**
 * A cursor-paged list: its rows, then a way to the next page while one
 * follows. A failure with nothing loaded fills the page; a failure after rows
 * are listed says so beneath them, keeping what is already read.
 */
@Composable
internal fun <T> PagedList(
    state: PagedUiState<T>,
    empty: String,
    key: (T) -> String,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
    modifier: Modifier = Modifier,
    header: LazyListScope.() -> Unit = {},
    row: @Composable (T) -> Unit,
) {
    LazyColumn(
        modifier = modifier.fillMaxSize(),
        contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge)),
    ) {
        header()
        if (state.isLoading) item(key = "loading") { LinearProgressIndicator(modifier = Modifier.fillMaxWidth()) }
        if (state.items.isEmpty() && !state.isLoading) {
            item(key = "empty") {
                state.error?.let { BeamErrorState(message = it.asString(), onRetry = onRetry) }
                    ?: BeamEmptyState(title = stringResource(R.string.admin_list_empty_title), description = empty)
            }
        }
        items(state.items, key = key) { row(it) }
        if (state.items.isNotEmpty()) {
            state.error?.let { error ->
                item(key = "error") { ListItem(headlineContent = { Text(error.asString()) }) }
            }
            if (state.hasNextPage) {
                item(key = "more") {
                    TextButton(
                        onClick = onLoadMore,
                        enabled = !state.isLoadingMore,
                        modifier = Modifier.fillMaxWidth().padding(BeamSpacing.Small),
                    ) {
                        Text(
                            if (state.isLoadingMore) {
                                stringResource(R.string.admin_list_loading_more)
                            } else {
                                stringResource(R.string.admin_list_load_more, state.items.size, state.total.toLong())
                            },
                        )
                    }
                }
            }
        }
    }
}

/** A severity as the log and the feed spell it. */
@StringRes
internal fun levelLabel(level: LogLevel): Int =
    when (level) {
        LogLevel.INFO -> R.string.admin_level_info
        LogLevel.WARNING -> R.string.admin_level_warning
        LogLevel.ERROR -> R.string.admin_level_error
        LogLevel.UNKNOWN -> R.string.admin_level_unknown
    }

/**
 * The device's medium date-and-time format in its current zone and locale.
 *
 * Built per call rather than once: both are the device's at the moment of
 * formatting, so a zone or language the user changes while the app runs is
 * the one shown, not the one the process started in.
 */
private fun instantFormat(): DateTimeFormatter =
    DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM).withZone(ZoneId.systemDefault())

/** A Unix timestamp as this device's local date and time. */
internal fun formatUnix(
    unix: Long,
    format: DateTimeFormatter = instantFormat(),
): String = format.format(Instant.ofEpochSecond(unix))

/**
 * A log line's RFC 3339 instant as this device's local date and time; text
 * that is not one is shown as the server sent it rather than hidden.
 */
internal fun loggedAt(
    rfc3339: String,
    format: DateTimeFormatter = instantFormat(),
): String =
    try {
        format.format(OffsetDateTime.parse(rfc3339).toInstant())
    } catch (_: DateTimeParseException) {
        rfc3339
    }
