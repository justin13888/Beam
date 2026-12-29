package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.resolve
import uniffi.beam_client_core.LibrarySummary
import kotlin.time.Duration.Companion.seconds

/** The admin dashboard, as a function of its state. */
@Composable
internal fun AdminScreen(
    state: LoadState<AdminUiState>,
    onScan: (String) -> Unit,
    onDeleteLibrary: (String) -> Unit,
    onSetUserDisabled: (String, Boolean) -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    onTelemetryRange: (TelemetryRange) -> Unit = {},
    onCreateLibrary: (name: String, rootPath: String) -> Unit = { _, _ -> },
    onMessageShown: () -> Unit = {},
    onOpen: (AdminPage) -> Unit = {},
) {
    val content = state.valueOrNull
    val snackbarHost = remember { SnackbarHostState() }
    val resources = LocalResources.current

    // Shown once and then cleared, so a configuration change does not replay
    // a confirmation the operator has already read.
    LaunchedEffect(content?.message) {
        content?.message?.let { message ->
            snackbarHost.showSnackbar(message.resolve(resources))
            onMessageShown()
        }
    }

    Box(modifier = modifier.fillMaxSize()) {
        when {
            content != null -> {
                AdminContent(
                    state = content,
                    onScan = onScan,
                    onDeleteLibrary = onDeleteLibrary,
                    onSetUserDisabled = onSetUserDisabled,
                    onTelemetryRange = onTelemetryRange,
                    onCreateLibrary = onCreateLibrary,
                    onRefresh = onRetry,
                    onOpen = onOpen,
                )
            }

            state is LoadState.Failure -> {
                BeamErrorState(
                    message = state.message.asString(),
                    onRetry = onRetry.takeIf { state.retryable },
                    modifier = Modifier.clearOfNavigationBar(),
                )
            }

            else -> {
                BeamLoading()
            }
        }

        // Last, so it is drawn over the list's rows, which are opaque.
        SnackbarHost(
            hostState = snackbarHost,
            modifier = Modifier.align(Alignment.BottomCenter).clearOfNavigationBar(),
        )
    }
}

@Composable
private fun AdminContent(
    state: AdminUiState,
    onScan: (String) -> Unit,
    onDeleteLibrary: (String) -> Unit,
    onSetUserDisabled: (String, Boolean) -> Unit,
    onTelemetryRange: (TelemetryRange) -> Unit,
    onCreateLibrary: (name: String, rootPath: String) -> Unit,
    onRefresh: () -> Unit,
    onOpen: (AdminPage) -> Unit,
) {
    val status = state.status
    var isAddingLibrary by rememberSaveable { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<LibrarySummary?>(null) }

    if (isAddingLibrary) {
        AddLibraryDialog(
            onAdd = { name, path ->
                isAddingLibrary = false
                onCreateLibrary(name, path)
            },
            onDismiss = { isAddingLibrary = false },
        )
    }

    // Deleting a library forgets everything indexed into it -- its titles,
    // watch history and matches -- so it is never one tap. The media itself
    // is never touched: Beam only reads the library's folder.
    deleting?.let { library ->
        DeleteLibraryDialog(
            library = library,
            onDelete = {
                deleting = null
                onDeleteLibrary(library.id)
            },
            onDismiss = { deleting = null },
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge)),
    ) {
        item(key = "server-header") { SectionHeader(title = stringResource(R.string.admin_section_server)) }
        item(key = "counts") {
            Row(
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = BeamSpacing.Medium),
                horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
            ) {
                StatCard(
                    stringResource(R.string.admin_stat_libraries),
                    status.counts.libraries.toString(),
                    Modifier.weight(1f),
                )
                StatCard(stringResource(R.string.admin_stat_files), status.counts.files.toString(), Modifier.weight(1f))
                StatCard(stringResource(R.string.admin_stat_users), status.counts.users.toString(), Modifier.weight(1f))
            }
        }
        item(key = "version") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.admin_version, status.version)) },
                supportingContent = {
                    Text(
                        stringResource(
                            R.string.admin_uptime,
                            status.uptimeSecs
                                .toLong()
                                .seconds
                                .toString(),
                        ),
                    )
                },
            )
        }

        item(key = "enrichment-header") { SectionHeader(title = stringResource(R.string.admin_section_metadata)) }
        item(key = "enrichment") {
            Row(
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = BeamSpacing.Medium),
                horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
            ) {
                StatCard(
                    stringResource(R.string.admin_status_enriched),
                    status.enrichment.enriched.toString(),
                    Modifier.weight(1f),
                )
                StatCard(
                    stringResource(R.string.admin_status_pending),
                    status.enrichment.pending.toString(),
                    Modifier.weight(1f),
                )
                // Failed and unmatched are shown separately because they need
                // different responses: a failure may resolve on a retry, an
                // unmatched file needs someone to rename it.
                StatCard(
                    stringResource(R.string.admin_status_failed),
                    status.enrichment.failed.toString(),
                    Modifier.weight(1f),
                )
                StatCard(
                    stringResource(R.string.admin_status_unmatched),
                    status.enrichment.unmatched.toString(),
                    Modifier.weight(1f),
                )
            }
        }
        item(key = "open-metadata") {
            val unmatched = status.enrichment.unmatched.asCount()
            val failed = status.enrichment.failed.asCount()
            OpenPageRow(
                stringResource(R.string.admin_open_metadata),
                listOf(
                    pluralStringResource(R.plurals.admin_metadata_unmatched, unmatched, unmatched),
                    pluralStringResource(R.plurals.admin_metadata_failed, failed, failed),
                ).joinToString(", "),
            ) { onOpen(AdminPage.Metadata) }
        }

        item(key = "operations-header") { SectionHeader(title = stringResource(R.string.admin_section_operations)) }
        items(OPERATION_PAGES, key = { "open-${it.title}" }) { row ->
            OpenPageRow(stringResource(row.title), stringResource(row.summary)) { onOpen(row.page) }
        }

        item(key = "libraries-header") {
            SectionHeader(
                title = stringResource(R.string.admin_section_libraries),
                actionLabel = stringResource(R.string.admin_refresh),
                onAction = onRefresh,
            )
        }
        items(state.libraries, key = { it.id }) { library ->
            LibraryRow(
                library = library,
                scan = state.scans[library.id],
                isStartingScan = state.scanningLibraryId == library.id,
                onScan = { onScan(library.id) },
                onDelete = { deleting = library },
            )
        }
        item(key = "add-library") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.admin_add_library)) },
                supportingContent = { Text(stringResource(R.string.admin_add_library_summary)) },
                leadingContent = { Icon(Icons.Rounded.Add, contentDescription = null) },
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .clickable { isAddingLibrary = true },
            )
        }

        if (state.users.isNotEmpty()) {
            item(key = "users-header") { SectionHeader(title = stringResource(R.string.admin_section_users)) }
            items(state.users, key = { it.id }) { user ->
                UserRow(user = user, onSetDisabled = onSetUserDisabled)
            }
        }

        if (status.recentScans.isNotEmpty()) {
            item(key = "scans-header") { SectionHeader(title = stringResource(R.string.admin_section_recent_activity)) }
            items(status.recentScans, key = { "${it.timestampUnix}-${it.message}" }) { scan ->
                ListItem(
                    headlineContent = { Text(scan.message) },
                    supportingContent = { Text(stringResource(levelLabel(scan.level))) },
                )
            }
        }

        playbackTelemetry(
            range = state.telemetryRange,
            telemetry = state.telemetry,
            error = state.telemetryError,
            onRange = onTelemetryRange,
        )
    }
}

/** One of the dashboard's rows that opens a page. */
private data class PageRow(
    val page: AdminPage,
    @param:StringRes val title: Int,
    @param:StringRes val summary: Int,
)

private val OPERATION_PAGES =
    listOf(
        PageRow(AdminPage.Logs, R.string.admin_page_logs, R.string.admin_open_logs_summary),
        PageRow(AdminPage.Events, R.string.admin_page_events, R.string.admin_open_events_summary),
        PageRow(AdminPage.UploadLimits, R.string.admin_page_upload_limits, R.string.admin_open_upload_limits_summary),
        PageRow(
            AdminPage.LibraryTelemetry,
            R.string.admin_page_library_telemetry,
            R.string.admin_open_library_telemetry_summary,
        ),
    )
