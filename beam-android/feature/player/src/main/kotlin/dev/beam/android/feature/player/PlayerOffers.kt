package dev.beam.android.feature.player

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Button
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.ui.asString
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.MarkerKind

// What the player offers over the picture of its own accord, whether or not
// the controls are up.

/**
 * An automatic switch to a smaller file, and the way back. A switch the viewer
 * never sees would be pretending to be adaptive bitrate.
 */
@Composable
internal fun BoxScope.DowngradeNotice(
    downgrade: SourceDowngrade,
    onUndo: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surface.copy(alpha = CARD_ALPHA),
        // Named, not derived: a translucent surface is not one of the
        // scheme's colours, so Surface would fall back to the white the
        // overlay draws its controls in.
        contentColor = MaterialTheme.colorScheme.onSurface,
        shape = MaterialTheme.shapes.large,
        modifier =
            Modifier
                .align(Alignment.TopCenter)
                .safeDrawingPadding()
                // Below the top row, not over it: at the top edge a long
                // notice covered the close and settings buttons and the
                // part indicator between them.
                .padding(top = TopRowHeight)
                .padding(BeamSpacing.Medium)
                .semantics {
                    isTraversalGroup = true
                    traversalIndex = PlayerTraversal.DOWNGRADE
                },
    ) {
        Row(
            modifier = Modifier.padding(horizontal = BeamSpacing.Medium, vertical = BeamSpacing.Small),
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = downgrade.message.asString(),
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f, fill = false),
            )
            TextButton(onClick = onUndo) { Text(stringResource(R.string.player_undo)) }
        }
    }
}

/** The episode after this one, once this one has ended. */
@Composable
internal fun BoxScope.UpNextCard(
    next: EpisodeSummary,
    focus: PlayerFocus,
    onPlay: () -> Unit,
    onDismiss: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surface.copy(alpha = CARD_ALPHA),
        contentColor = MaterialTheme.colorScheme.onSurface,
        shape = MaterialTheme.shapes.large,
        modifier =
            Modifier
                .align(Alignment.BottomEnd)
                .safeDrawingPadding()
                .padding(BeamSpacing.Large)
                .semantics {
                    isTraversalGroup = true
                    traversalIndex = PlayerTraversal.UP_NEXT
                },
    ) {
        Column(
            modifier = Modifier.padding(BeamSpacing.Medium),
            verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        ) {
            Text(stringResource(R.string.player_up_next), style = MaterialTheme.typography.labelMedium)
            Text(next.title, style = MaterialTheme.typography.titleMedium)
            Row(horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small)) {
                TextButton(onClick = onDismiss) { Text(stringResource(R.string.player_not_now)) }
                // Named for the episode it plays: "Play" alone is
                // also the transport button's label while paused.
                val playNext = stringResource(R.string.player_play_next, next.title)
                Button(
                    onClick = onPlay,
                    modifier =
                        Modifier
                            .focusRequester(focus.playNext)
                            .semantics { contentDescription = playNext },
                ) { Text(stringResource(R.string.player_play)) }
            }
        }
    }
}

/** The way past what is playing. Said aloud as it appears, since it is gone again in a minute. */
@Composable
internal fun BoxScope.SkipButton(
    @StringRes label: Int,
    focus: PlayerFocus,
    onSkip: () -> Unit,
) {
    Button(
        onClick = onSkip,
        modifier =
            Modifier
                .align(Alignment.BottomEnd)
                .safeDrawingPadding()
                // Above the seek bar, where the bar's own controls end.
                .padding(end = BeamSpacing.Large, bottom = SeekBarHeight)
                .focusRequester(focus.skip)
                .semantics {
                    traversalIndex = PlayerTraversal.SKIP
                    liveRegion = LiveRegionMode.Polite
                },
    ) { Text(stringResource(label)) }
}

@StringRes
internal fun MarkerKind.skipLabel(): Int =
    when (this) {
        MarkerKind.RECAP -> R.string.player_skip_recap
        MarkerKind.INTRO -> R.string.player_skip_intro
        MarkerKind.CREDITS -> R.string.player_skip_credits
        MarkerKind.PREVIEW -> R.string.player_skip_preview
    }

private const val CARD_ALPHA = 0.92f

/** The top row's height: the close and settings buttons' 48dp touch targets. */
private val TopRowHeight = 48.dp

/** The seek bar with the times under it, and room to miss it by. */
private val SeekBarHeight = 96.dp
