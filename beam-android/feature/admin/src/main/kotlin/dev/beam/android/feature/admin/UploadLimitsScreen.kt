package dev.beam.android.feature.admin

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.resolve
import uniffi.beam_client_core.UploadLimits

/** How fast files may leave the server, and ways to change that. */
@Composable
internal fun UploadLimitsScreen(
    state: UploadLimitsUiState,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    onType: (UploadLimit, String) -> Unit,
    onSave: () -> Unit,
    onRemove: (UploadLimit) -> Unit,
    onUseConfigured: () -> Unit,
    modifier: Modifier = Modifier,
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

    Box(modifier = modifier.fillMaxSize()) {
        Column(modifier = Modifier.fillMaxSize().imePadding()) {
            PageHeader(
                title = stringResource(R.string.admin_page_upload_limits),
                onBack = onBack,
                onRefresh = onRefresh,
            )
            val inForce = state.inForce
            when {
                inForce != null -> {
                    if (state.isBusy) LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    UploadLimitsContent(state, inForce, onType, onSave, onRemove, onUseConfigured)
                }

                state.error != null -> {
                    BeamErrorState(
                        message = state.error.asString(),
                        onRetry = onRefresh.takeIf { state.isRetryable },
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
private fun UploadLimitsContent(
    state: UploadLimitsUiState,
    inForce: UploadLimits,
    onType: (UploadLimit, String) -> Unit,
    onSave: () -> Unit,
    onRemove: (UploadLimit) -> Unit,
    onUseConfigured: () -> Unit,
) {
    LazyColumn(
        contentPadding =
            listContentPadding(
                PaddingValues(
                    start = BeamSpacing.Medium,
                    end = BeamSpacing.Medium,
                    bottom = BeamSpacing.ExtraLarge,
                ),
            ),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
    ) {
        item(key = "about") { Text(stringResource(R.string.admin_upload_limits_about)) }
        items(UploadLimit.entries, key = { it.name }) { limit ->
            UploadLimitField(
                limit = limit,
                text = state.text(limit),
                inForce = inForce[limit],
                isRefused = limit in state.refused,
                isEnabled = !state.isBusy,
                onType = { onType(limit, it) },
                onRemove = { onRemove(limit) },
            )
        }
        item(key = "save") {
            Button(onClick = onSave, enabled = state.typed.isNotEmpty() && !state.isBusy) {
                Text(stringResource(R.string.admin_upload_limits_save))
            }
        }
        item(key = "configured") {
            Column(verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small)) {
                Text(
                    text = stringResource(R.string.admin_upload_limits_configured_help),
                    style = MaterialTheme.typography.bodySmall,
                )
                OutlinedButton(onClick = onUseConfigured, enabled = !state.isBusy) {
                    Text(stringResource(R.string.admin_upload_limits_use_configured))
                }
            }
        }
    }
}

/** One limit: its field, what is in force or why the value is refused, and a way to lift it. */
@Composable
private fun UploadLimitField(
    limit: UploadLimit,
    text: String,
    inForce: UInt?,
    isRefused: Boolean,
    isEnabled: Boolean,
    onType: (String) -> Unit,
    onRemove: () -> Unit,
) {
    val refusal =
        stringResource(R.string.admin_upload_limit_refused, formatMbps(LEAST_KBPS), formatMbps(MOST_KBPS))
    Column {
        OutlinedTextField(
            value = text,
            onValueChange = onType,
            label = { Text(stringResource(limit.label)) },
            supportingText = {
                Text(
                    if (isRefused) {
                        refusal
                    } else {
                        val now =
                            inForce?.let { stringResource(R.string.admin_upload_limit_in_force, formatMbps(it)) }
                                ?: stringResource(R.string.admin_upload_limit_none_in_force)
                        "$now ${stringResource(limit.help)}"
                    },
                )
            },
            isError = isRefused,
            enabled = isEnabled,
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            // Material's own says only "Invalid input".
            modifier = Modifier.fillMaxWidth().semantics { if (isRefused) error(refusal) },
        )
        if (inForce != null) {
            TextButton(onClick = onRemove, enabled = isEnabled, modifier = Modifier.padding(top = BeamSpacing.Small)) {
                Text(stringResource(limit.remove))
            }
        }
    }
}
