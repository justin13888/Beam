package dev.beam.android.feature.auth

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus
import uniffi.beam_client_core.DeviceLoginPrompt

/** The code to approve on another device (ADR-0017), while the viewer does. */
@Composable
internal fun DeviceCode(
    prompt: DeviceLoginPrompt,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.fillMaxSize().padding(BeamSpacing.Large),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
    ) {
        Text(
            text = stringResource(R.string.auth_approve_device),
            style = MaterialTheme.typography.headlineSmall,
            modifier = Modifier.semantics { heading() },
        )
        Text(
            text = stringResource(R.string.auth_approve_device_instructions, prompt.verificationUri),
            style = MaterialTheme.typography.bodyMedium,
        )
        Text(
            text = prompt.userCode,
            style = MaterialTheme.typography.displaySmall,
        )
        CircularProgressIndicator()
        Button(onClick = onCancel, modifier = Modifier.entryFocus(rememberEntryFocus())) {
            Text(stringResource(R.string.auth_cancel))
        }
    }
}
