package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Forward30
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay10
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing

/** Rewind, play or pause, and fast-forward, in the centre of the player. */
@Composable
internal fun TransportRow(
    isPlaying: Boolean,
    onTogglePlayPause: () -> Unit,
    onRewind: () -> Unit,
    onFastForward: () -> Unit,
    playPauseFocus: FocusRequester,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Large),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = onRewind) {
            Icon(Icons.Rounded.Replay10, contentDescription = stringResource(R.string.player_rewind))
        }
        IconButton(onClick = onTogglePlayPause, modifier = Modifier.focusRequester(playPauseFocus)) {
            Icon(
                imageVector =
                    if (isPlaying) {
                        Icons.Rounded.Pause
                    } else {
                        Icons.Rounded.PlayArrow
                    },
                contentDescription = stringResource(if (isPlaying) R.string.player_pause else R.string.player_play),
            )
        }
        IconButton(onClick = onFastForward) {
            Icon(Icons.Rounded.Forward30, contentDescription = stringResource(R.string.player_fast_forward))
        }
    }
}
