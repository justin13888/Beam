package dev.beam.android.feature.admin

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.resolve
import uniffi.beam_client_core.MatchCandidate
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.PinSource
import kotlin.math.roundToInt

/** One title's fix-match -- a search, then a pick -- and its field locks. */
@Composable
internal fun TitleMetadataScreen(
    title: String,
    state: TitleMetadataUiState,
    onBack: () -> Unit,
    onSearch: (query: String, year: UInt?) -> Unit,
    onFixMatch: (MatchCandidate) -> Unit,
    onClearMatch: () -> Unit,
    onToggleLock: (MetadataField) -> Unit,
    onSaveLocks: () -> Unit,
    modifier: Modifier = Modifier,
    onRetry: () -> Unit = {},
    onMessageShown: () -> Unit = {},
) {
    val snackbarHost = remember { SnackbarHostState() }
    val resources = LocalResources.current
    LaunchedEffect(state.message) {
        state.message?.let { message ->
            snackbarHost.showSnackbar(message.resolve(resources))
            onMessageShown()
        }
    }
    var picking by remember { mutableStateOf<MatchCandidate?>(null) }
    picking?.let { candidate ->
        // Fixing a match replaces the title's metadata with the candidate's,
        // so it is confirmed rather than one tap on a search result.
        AlertDialog(
            onDismissRequest = { picking = null },
            title = { Text(stringResource(R.string.admin_match_confirm_title, candidate.title)) },
            text = { Text(stringResource(R.string.admin_match_confirm_body, candidate.externalRef)) },
            confirmButton = {
                TextButton(onClick = {
                    picking = null
                    onFixMatch(candidate)
                }) { Text(stringResource(R.string.admin_match)) }
            },
            dismissButton = {
                TextButton(onClick = { picking = null }) { Text(stringResource(R.string.admin_cancel)) }
            },
        )
    }

    Box(modifier = modifier.fillMaxSize()) {
        Column(modifier = Modifier.fillMaxSize()) {
            PageHeader(title = title, onBack = onBack)
            if (state.isSaving) LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
            val enrichment = state.enrichment
            when {
                enrichment != null -> {
                    TitleMetadataContent(state, enrichment, onSearch, onClearMatch, onToggleLock, onSaveLocks) {
                        picking =
                            it
                    }
                }

                state.error != null -> {
                    BeamErrorState(
                        message = state.error.asString(),
                        onRetry = onRetry,
                        modifier = Modifier.clearOfNavigationBar(),
                    )
                }

                else -> {
                    BeamLoading()
                }
            }
        }
        SnackbarHost(hostState = snackbarHost, modifier = Modifier.align(Alignment.BottomCenter).clearOfNavigationBar())
    }
}

@Composable
private fun TitleMetadataContent(
    state: TitleMetadataUiState,
    enrichment: uniffi.beam_client_core.MediaEnrichment,
    onSearch: (query: String, year: UInt?) -> Unit,
    onClearMatch: () -> Unit,
    onToggleLock: (MetadataField) -> Unit,
    onSaveLocks: () -> Unit,
    onPick: (MatchCandidate) -> Unit,
) {
    var query by rememberSaveable { mutableStateOf("") }
    var year by rememberSaveable { mutableStateOf("") }
    LazyColumn(contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge))) {
        item(key = "status") {
            ListItem(
                overlineContent = { Text(enrichmentOverline(enrichment).asString()) },
                headlineContent = { Text(enrichment.title) },
                supportingContent = enrichmentDetail(enrichment)?.let { detail -> { Text(detail.asString()) } },
            )
        }
        if (enrichment.pinSource == PinSource.ADMIN) {
            item(key = "clear") {
                OutlinedButton(
                    onClick = onClearMatch,
                    enabled = !state.isSaving,
                    modifier = Modifier.padding(horizontal = BeamSpacing.Medium),
                ) { Text(stringResource(R.string.admin_clear_fixed_match)) }
            }
        }

        item(key = "search-header") { SectionHeader(title = stringResource(R.string.admin_fix_match)) }
        item(key = "search") {
            Column(
                modifier = Modifier.padding(horizontal = BeamSpacing.Medium),
                verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
            ) {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    label = { Text(stringResource(R.string.admin_search)) },
                    placeholder = { Text(enrichment.title) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = year,
                        onValueChange = { typed -> year = typed.filter(Char::isDigit).take(YEAR_DIGITS) },
                        label = { Text(stringResource(R.string.admin_year)) },
                        placeholder = { Text(enrichment.year?.toString() ?: "") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                    )
                    val searchMatches = stringResource(R.string.admin_search_matches)
                    Button(
                        onClick = { onSearch(query, year.toUIntOrNull()) },
                        enabled = !state.isSearching,
                        modifier = Modifier.semantics { contentDescription = searchMatches },
                    ) {
                        Text(stringResource(R.string.admin_search))
                    }
                }
            }
        }
        if (state.isSearching) item(key = "searching") { LinearProgressIndicator(modifier = Modifier.fillMaxWidth()) }
        state.searchError?.let { error ->
            item(key = "search-error") { ListItem(headlineContent = { Text(error.asString()) }) }
        }
        state.candidates?.let { candidates ->
            if (candidates.isEmpty()) {
                item(key = "no-candidates") {
                    ListItem(headlineContent = { Text(stringResource(R.string.admin_no_candidates)) })
                }
            }
            items(candidates, key = { it.externalRef }) { candidate ->
                val heading = titleWithYear(candidate.title, candidate.year).asString()
                val pickCandidate = stringResource(R.string.admin_pick_candidate, heading)
                ListItem(
                    headlineContent = { Text(heading) },
                    supportingContent = { Text(candidateDetail(candidate).asString()) },
                    trailingContent = {
                        TextButton(
                            onClick = { onPick(candidate) },
                            enabled = !state.isSaving,
                            modifier = Modifier.semantics { contentDescription = pickCandidate },
                        ) {
                            Text(stringResource(R.string.admin_pick))
                        }
                    },
                )
            }
        }

        item(key = "locks-header") {
            SectionHeader(
                title = stringResource(R.string.admin_locked_fields),
                actionLabel = stringResource(R.string.admin_save).takeIf { state.hasUnsavedLocks && !state.isSaving },
                onAction = onSaveLocks.takeIf { state.hasUnsavedLocks && !state.isSaving },
            )
        }
        items(lockableFields(enrichment.kind), key = { it.name }) { field ->
            // The row is the checkbox: one control a screen reader announces as
            // "Lock Year, checkbox, checked", rather than a label and, beside
            // it, a checkbox that says only "checked".
            val lockField = stringResource(R.string.admin_lock_field, stringResource(fieldLabel(field)))
            ListItem(
                headlineContent = { Text(stringResource(fieldLabel(field))) },
                trailingContent = { Checkbox(checked = field in state.locks, onCheckedChange = null) },
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .toggleable(
                            value = field in state.locks,
                            role = Role.Checkbox,
                            onValueChange = { onToggleLock(field) },
                        ).semantics { contentDescription = lockField },
            )
        }

        // The status above names the first few.
        if (enrichment.files.size > LISTED_FILES) {
            item(key = "files-header") { SectionHeader(title = stringResource(R.string.admin_files)) }
            items(enrichment.files) { file ->
                ListItem(
                    overlineContent = { Text(file.libraryName) },
                    headlineContent = { Text(file.path) },
                )
            }
        }
    }
}

/** A candidate's provider reference, original title and how well it scores. */
internal fun candidateDetail(candidate: MatchCandidate): UiText =
    UiText.Joined(
        listOfNotNull(
            candidate.externalRef.verbatim(),
            candidate.originalTitle?.takeIf { it != candidate.title }?.verbatim(),
            uiText(R.string.admin_candidate_score, (candidate.score.coerceIn(0.0, 1.0) * 100).roundToInt()),
        ),
        separator = " · ",
    )

private const val YEAR_DIGITS = 4
