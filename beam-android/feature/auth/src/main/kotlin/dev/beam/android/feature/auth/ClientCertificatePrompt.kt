package dev.beam.android.feature.auth

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.ui.asString

/**
 * Says what is wrong with the client certificate -- none chosen, gone from the
 * device, out of date, or refused -- and offers to choose another.
 *
 * Not shown the first time a server asks: Android's own picker opens then,
 * and names the server itself.
 */
@Composable
internal fun ClientCertificatePrompt(
    need: ClientCertificateNeed,
    onChoose: () -> Unit,
    onDecline: () -> Unit,
    modifier: Modifier = Modifier,
) {
    AlertDialog(
        modifier = modifier,
        onDismissRequest = onDecline,
        title = { Text(stringResource(R.string.auth_client_certificate_title)) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(BeamSpacing.Compact),
            ) {
                Text(text = need.reason.asString(), style = MaterialTheme.typography.bodyMedium)
                Text(
                    text = stringResource(R.string.auth_client_certificate_where),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = onChoose) { Text(stringResource(R.string.auth_client_certificate_choose)) }
        },
        dismissButton = {
            TextButton(onClick = onDecline) { Text(stringResource(R.string.auth_cancel)) }
        },
    )
}
