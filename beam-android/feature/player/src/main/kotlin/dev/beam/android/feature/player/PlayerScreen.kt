package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamVideoColors
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.designsystem.TelevisionOverscan
import dev.beam.android.core.ui.asString

/**
 * The transport controls, over whatever surface is rendering the video.
 *
 * The surface itself is supplied by the caller, because it is a platform view
 * whose lifetime belongs to the activity -- and because that keeps this
 * composable renderable in a screenshot test, which a `SurfaceView` is not.
 */
@Composable
internal fun PlayerControls(
    state: PlayerScreenState,
    onTogglePlayPause: () -> Unit,
    onSeek: (Long) -> Unit,
    onRewind: () -> Unit,
    onFastForward: () -> Unit,
    onOpenSettings: () -> Unit,
    onClose: () -> Unit,
    onPlayNext: () -> Unit,
    onDismissNext: () -> Unit,
    onUndoDowngrade: () -> Unit,
    modifier: Modifier = Modifier,
    posture: PlayerPosture = PlayerPosture.Flat,
    focus: PlayerFocus = remember { PlayerFocus() },
) {
    val isTelevision = LocalIsTelevision.current
    // A picture-in-picture window shows the picture and nothing else: it is
    // too small to touch, and the system draws its own controls over it.
    if (state.isInPictureInPicture) return

    // The controls sit on the video, which is black wherever it is not
    // picture, so they are drawn light whatever the app's theme: in the light
    // theme the inherited content colour is a dark one, and dark icons on a
    // black frame are invisible. The cards that carry their own surface set
    // their own content colour.
    CompositionLocalProvider(LocalContentColor provides BeamVideoColors.OnVideo) {
        Box(
            modifier =
                modifier
                    .fillMaxSize()
                    .then(if (isTelevision) Modifier.windowInsetsPadding(TelevisionOverscan) else Modifier)
                    // One traversal group, ordered by [PlayerTraversal] rather
                    // than by where each control happens to sit.
                    .semantics { isTraversalGroup = true },
        ) {
            PlayerOverlay(
                state = state,
                // Below the fold the controls cover nothing, so they stay:
                // hiding them would leave half the screen black.
                areControlsVisible =
                    state.areControlsVisible ||
                        posture is PlayerPosture.Tabletop ||
                        // The way out of a failure, for a remote to be on.
                        (isTelevision && state.playback.error != null),
                focus = focus,
                onTogglePlayPause = onTogglePlayPause,
                onSeek = onSeek,
                onRewind = onRewind,
                onFastForward = onFastForward,
                onOpenSettings = onOpenSettings,
                onClose = onClose,
                onPlayNext = onPlayNext,
                onDismissNext = onDismissNext,
                onUndoDowngrade = onUndoDowngrade,
            )
        }
    }
}

@Composable
private fun BoxScope.PlayerOverlay(
    state: PlayerScreenState,
    areControlsVisible: Boolean,
    focus: PlayerFocus,
    onTogglePlayPause: () -> Unit,
    onSeek: (Long) -> Unit,
    onRewind: () -> Unit,
    onFastForward: () -> Unit,
    onOpenSettings: () -> Unit,
    onClose: () -> Unit,
    onPlayNext: () -> Unit,
    onDismissNext: () -> Unit,
    onUndoDowngrade: () -> Unit,
) {
    val playback = state.playback
    if (playback.isBuffering) {
        CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
    }

    playback.error?.let { failure ->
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
            }
        }
    }

    if (areControlsVisible) {
        IconButton(
            onClick = onClose,
            modifier =
                Modifier
                    .align(Alignment.TopStart)
                    .safeDrawingPadding()
                    .focusRequester(focus.close)
                    .semantics { traversalIndex = PlayerTraversal.CLOSE },
        ) {
            Icon(Icons.Rounded.Close, contentDescription = stringResource(R.string.player_close))
        }

        IconButton(
            onClick = onOpenSettings,
            modifier =
                Modifier
                    .align(Alignment.TopEnd)
                    .safeDrawingPadding()
                    .semantics { traversalIndex = PlayerTraversal.SETTINGS },
        ) {
            Icon(Icons.Rounded.Tune, contentDescription = stringResource(R.string.player_settings))
        }

        // Position and duration are the part's, so the viewer is told
        // which part they are in rather than seeing the film "restart".
        if (playback.partCount > 1) {
            Text(
                text = stringResource(R.string.player_part_of, playback.partIndex + 1, playback.partCount),
                style = MaterialTheme.typography.labelLarge,
                modifier =
                    Modifier
                        .align(Alignment.TopCenter)
                        .safeDrawingPadding()
                        .padding(top = BeamSpacing.Compact)
                        .semantics { traversalIndex = PlayerTraversal.PART },
            )
        }

        // A failure's message takes the centre the transport row would hold.
        // The row is no use then: a failed player does not start again on
        // resume, and a seek has nothing to move through.
        if (playback.error == null) {
            TransportRow(
                isPlaying = playback.isPlaying,
                onTogglePlayPause = onTogglePlayPause,
                onRewind = onRewind,
                onFastForward = onFastForward,
                playPauseFocus = focus.playPause,
                modifier =
                    Modifier
                        .align(Alignment.Center)
                        .semantics {
                            isTraversalGroup = true
                            traversalIndex = PlayerTraversal.TRANSPORT
                        },
            )
        }

        Scrubber(
            playback = playback,
            onSeek = onSeek,
            focus = focus.scrubber,
            modifier =
                Modifier
                    .align(Alignment.BottomCenter)
                    .safeDrawingPadding()
                    .padding(horizontal = BeamSpacing.Medium)
                    .semantics {
                        isTraversalGroup = true
                        traversalIndex = PlayerTraversal.SCRUBBER
                    },
        )
    }

    // Shown whether or not the controls are: an automatic switch the viewer
    // never sees would be pretending to be adaptive bitrate.
    state.downgrade?.let { downgrade ->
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
                TextButton(onClick = onUndoDowngrade) { Text(stringResource(R.string.player_undo)) }
            }
        }
    }

    if (state.isOfferingNext) {
        state.upNext?.let { next ->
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
                        TextButton(onClick = onDismissNext) { Text(stringResource(R.string.player_not_now)) }
                        // Named for the episode it plays: "Play" alone is
                        // also the transport button's label while paused.
                        val playNext = stringResource(R.string.player_play_next, next.title)
                        Button(
                            onClick = onPlayNext,
                            modifier =
                                Modifier
                                    .focusRequester(focus.playNext)
                                    .semantics { contentDescription = playNext },
                        ) { Text(stringResource(R.string.player_play)) }
                    }
                }
            }
        }
    }
}

private const val CARD_ALPHA = 0.92f

/** The top row's height: the close and settings buttons' 48dp touch targets. */
private val TopRowHeight = 48.dp
