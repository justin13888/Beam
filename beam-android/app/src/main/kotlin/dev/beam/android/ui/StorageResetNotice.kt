package dev.beam.android.ui

import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.R

/**
 * Says why the app is asking for a server again: what it had stored was
 * damaged, so it was cleared.
 */
@Composable
internal fun StorageResetNotice(
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    AlertDialog(
        modifier = modifier,
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.storage_reset_title)) },
        // Scrolls, so a large font on a short window can still reach the end.
        text = {
            Text(
                stringResource(R.string.storage_reset_message),
                modifier = Modifier.verticalScroll(rememberScrollState()),
            )
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.storage_reset_dismiss)) }
        },
    )
}
