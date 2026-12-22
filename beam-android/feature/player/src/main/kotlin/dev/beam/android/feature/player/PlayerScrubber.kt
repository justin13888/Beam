package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.ui.Format

/**
 * The seek bar, with the position and the duration under it.
 *
 * A screen reader hears it as one control, "Playback position", whose state is
 * the time in words -- "20:34 of 1:45:00" -- rather than a bare percentage.
 */
@Composable
internal fun Scrubber(
    playback: PlaybackUiState,
    onSeek: (Long) -> Unit,
    modifier: Modifier = Modifier,
) {
    // While the viewer is dragging, the slider follows the finger rather than
    // the player: reading the position back mid-drag makes the thumb fight the
    // gesture and snap backwards on every frame.
    var scrubbing by remember { mutableStateOf<Float?>(null) }
    val duration = playback.durationMs.takeIf { it > 0L }
    val fraction = scrubbing ?: playback.progress ?: 0f

    val shown = (duration?.times(fraction))?.toLong() ?: playback.positionMs
    val positionLabel = stringResource(R.string.player_position)
    val positionState =
        duration?.let {
            stringResource(R.string.player_position_of, Format.timecode(shown / 1_000.0), Format.timecode(it / 1_000.0))
        }
    Column(modifier = modifier.fillMaxWidth()) {
        Slider(
            value = fraction,
            onValueChange = { scrubbing = it },
            onValueChangeFinished = {
                val target = scrubbing
                scrubbing = null
                if (duration != null && target != null) {
                    onSeek((duration * target).toLong())
                }
            },
            enabled = duration != null,
            modifier =
                Modifier
                    .fillMaxWidth()
                    .semantics {
                        // A slider alone is read as a bare percentage; the
                        // viewer wants the time, which the labels below show.
                        contentDescription = positionLabel
                        positionState?.let { stateDescription = it }
                    },
        )
        Row(
            // Said by the seek bar itself, so not said twice.
            modifier = Modifier.fillMaxWidth().clearAndSetSemantics {},
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = Format.timecode(shown / 1_000.0),
                style = MaterialTheme.typography.labelSmall,
            )
            Text(
                text = duration?.let { Format.timecode(it / 1_000.0) } ?: "",
                style = MaterialTheme.typography.labelSmall,
            )
        }
    }
}
