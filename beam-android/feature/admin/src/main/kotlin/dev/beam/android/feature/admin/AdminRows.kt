package dev.beam.android.feature.admin

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.ui.asString
import uniffi.beam_client_core.AdminUser
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.ScanJob

@Composable
internal fun StatCard(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
) {
    // One stop for a screen reader, "412, Files", rather than a bare number
    // and then, separately, what it counts.
    Card(modifier = modifier.semantics(mergeDescendants = true) {}) {
        Column(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .padding(BeamSpacing.Compact),
            horizontalAlignment = androidx.compose.ui.Alignment.CenterHorizontally,
        ) {
            Text(text = value, style = MaterialTheme.typography.headlineSmall)
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
internal fun LibraryRow(
    library: LibrarySummary,
    scan: ScanJob?,
    isStartingScan: Boolean,
    onScan: () -> Unit,
    onDelete: () -> Unit,
) {
    val underWay = scan?.state?.isUnderWay() == true
    ListItem(
        headlineContent = { Text(library.name) },
        supportingContent = {
            Column(verticalArrangement = Arrangement.spacedBy(BeamSpacing.Tiny)) {
                // The plural form is chosen by an Int; a count past it reads as "many" either way.
                val quantity = library.size.coerceAtMost(Int.MAX_VALUE.toUInt()).toInt()
                val files = pluralStringResource(R.plurals.admin_library_files, quantity, library.size.toLong())
                Text(listOfNotNull(files, scan?.let(::scanSummary)?.asString()).joinToString(" · "))
                if (underWay) {
                    // Determinate once the walk has counted the files, until
                    // then an honest "working on it".
                    val fraction = scan?.scanFraction()
                    if (fraction != null) {
                        LinearProgressIndicator(progress = { fraction }, modifier = Modifier.fillMaxWidth())
                    } else {
                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    }
                }
            }
        },
        trailingContent = {
            if (isStartingScan) {
                CircularProgressIndicator(modifier = Modifier.size(20.dp), strokeWidth = 2.dp)
            } else {
                // Named for the library to a screen reader, so each row's
                // buttons are not one more "Scan" and "Delete" among many.
                val scanLibrary = stringResource(R.string.admin_scan_library, library.name)
                val deleteLibrary = stringResource(R.string.admin_delete_library, library.name)
                Row {
                    TextButton(
                        onClick = onScan,
                        enabled = !underWay,
                        modifier = Modifier.semantics { contentDescription = scanLibrary },
                    ) { Text(stringResource(R.string.admin_scan)) }
                    TextButton(
                        onClick = onDelete,
                        modifier = Modifier.semantics { contentDescription = deleteLibrary },
                    ) { Text(stringResource(R.string.admin_delete)) }
                }
            }
        },
    )
}

/**
 * Deleting a library forgets everything indexed into it, so it is asked
 * rather than done on one tap.
 */
@Composable
internal fun DeleteLibraryDialog(
    library: LibrarySummary,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.admin_delete_library_title, library.name)) },
        text = { Text(stringResource(R.string.admin_delete_library_body)) },
        confirmButton = { TextButton(onClick = onDelete) { Text(stringResource(R.string.admin_delete)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.admin_cancel)) } },
    )
}

@Composable
internal fun AddLibraryDialog(
    onAdd: (name: String, rootPath: String) -> Unit,
    onDismiss: () -> Unit,
) {
    var name by rememberSaveable { mutableStateOf("") }
    var path by rememberSaveable { mutableStateOf("") }
    val canAdd = name.isNotBlank() && path.isNotBlank()

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.admin_add_library)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(R.string.admin_library_name)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = path,
                    onValueChange = { path = it },
                    label = { Text(stringResource(R.string.admin_library_folder)) },
                    placeholder = { Text(stringResource(R.string.admin_library_folder_placeholder)) },
                    supportingText = { Text(stringResource(R.string.admin_library_folder_help)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { onAdd(name.trim(), path.trim()) }, enabled = canAdd) {
                Text(stringResource(R.string.admin_add))
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.admin_cancel)) } },
    )
}

/** A dashboard row that opens one of the admin area's pages. */
@Composable
internal fun OpenPageRow(
    title: String,
    summary: String,
    onOpen: () -> Unit,
) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(summary) },
        trailingContent = { Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, contentDescription = null) },
        modifier = Modifier.fillMaxWidth().clickable(onClick = onOpen),
    )
}

@Composable
internal fun UserRow(
    user: AdminUser,
    onSetDisabled: (String, Boolean) -> Unit,
) {
    ListItem(
        headlineContent = { Text(user.displayName) },
        supportingContent = {
            Text(
                listOfNotNull(
                    user.email,
                    stringResource(R.string.admin_user_administrator).takeIf { user.isAdmin },
                    stringResource(R.string.admin_user_blocked).takeIf { user.disabled },
                ).joinToString(" · "),
            )
        },
        trailingContent = {
            val named =
                stringResource(
                    if (user.disabled) R.string.admin_user_unblock_named else R.string.admin_user_block_named,
                    user.displayName,
                )
            TextButton(
                onClick = { onSetDisabled(user.id, !user.disabled) },
                modifier = Modifier.semantics { contentDescription = named },
            ) {
                Text(stringResource(if (user.disabled) R.string.admin_user_unblock else R.string.admin_user_block))
            }
        },
    )
}
