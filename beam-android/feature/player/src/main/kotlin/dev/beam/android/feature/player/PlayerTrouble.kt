package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamVideoColors
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackInterruption
import dev.beam.android.core.ui.asString

/** Why playback stopped, and what the viewer can do about it. */
@Composable
internal fun BoxScope.FailureNotice(
    failure: PlaybackFailure,
    focus: PlayerFocus,
    onRetry: () -> Unit,
    onOpenSettings: () -> Unit,
    onCopyReport: () -> Unit,
) {
    Column(
        modifier =
            Modifier
                .align(Alignment.Center)
                .padding(BeamSpacing.Large)
                .semantics {
                    isTraversalGroup = true
                    traversalIndex = PlayerTraversal.ERROR
                },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
    ) {
        Text(text = failure.message.asString(), style = MaterialTheme.typography.bodyLarge)
        if (failure.suggestsAnotherSource) {
            // The only useful action for a decoder failure: Beam never
            // transcodes, so retrying the same file fails identically.
            Button(
                onClick = onOpenSettings,
                modifier = Modifier.focusRequester(focus.failureAction),
            ) { Text(stringResource(R.string.player_choose_another_source)) }
        } else if (failure.isRetryable) {
            Button(
                onClick = onRetry,
                modifier = Modifier.focusRequester(focus.failureAction),
            ) { Text(stringResource(R.string.player_try_again)) }
        }
        TextButton(
            onClick = onCopyReport,
            // The theme's own is too dark to read on black in a light theme.
            colors = ButtonDefaults.textButtonColors(contentColor = BeamVideoColors.OnVideo),
        ) { Text(stringResource(R.string.player_copy_report)) }
    }
}

/** Why nothing plays just now, while the player is still trying. */
@Composable
internal fun BoxScope.InterruptionNotice(interruption: PlaybackInterruption) {
    Surface(
        color = BeamVideoColors.Backdrop.copy(alpha = NOTICE_ALPHA),
        contentColor = BeamVideoColors.OnVideo,
        shape = MaterialTheme.shapes.large,
        modifier =
            Modifier
                .align(Alignment.Center)
                // Under the spinner, and the transport row where that is up.
                .padding(top = 160.dp, start = BeamSpacing.Medium, end = BeamSpacing.Medium)
                .semantics {
                    traversalIndex = PlayerTraversal.ERROR
                    liveRegion = LiveRegionMode.Polite
                },
    ) {
        Text(
            text =
                stringResource(
                    when (interruption) {
                        PlaybackInterruption.Reconnecting -> R.string.player_reconnecting
                        PlaybackInterruption.ServerUnreachable -> R.string.player_server_unreachable
                    },
                ),
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(horizontal = BeamSpacing.Medium, vertical = BeamSpacing.Small),
        )
    }
}

private const val NOTICE_ALPHA = 0.75f
