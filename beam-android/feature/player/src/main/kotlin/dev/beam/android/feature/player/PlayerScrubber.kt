package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamVideoColors
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.joinMetadata
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.currentChapter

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
    focus: FocusRequester,
    modifier: Modifier = Modifier,
) {
    // While the viewer is dragging, the slider follows the finger rather than
    // the player: reading the position back mid-drag makes the thumb fight the
    // gesture and snap backwards on every frame.
    var scrubbing by remember { mutableStateOf<Float?>(null) }
    val duration = playback.durationMs.takeIf { it > 0L }
    val fraction = scrubbing ?: playback.progress ?: 0f

    val shown = (duration?.times(fraction))?.toLong() ?: playback.positionMs
    val isRightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    // A press moves by the transport buttons' own skips, rather than by the
    // slider's hundredth, which in a film is over a minute. Held, it runs on
    // and seeks once, when it is let go: the slider's own handling of the
    // key's release is what ends the drag.
    val skipWithRemote = { event: KeyEvent ->
        val action = remoteAction(event.key, hasControls = false, isRightToLeft)
        val step = action?.skipMs()
        if (duration == null || step == null || event.type != KeyEventType.KeyDown) {
            false
        } else {
            // Read afresh: a held key repeats faster than this recomposes.
            val from = scrubbing ?: playback.progress ?: 0f
            scrubbing = (from + step.toFloat() / duration).coerceIn(0f, 1f)
            true
        }
    }
    val chapters = playback.part?.chapters.orEmpty()
    val chapter = currentChapter(chapters, shown)?.let { chapterTitle(chapters, it.toInt()) }
    val positionLabel = stringResource(R.string.player_position)
    val positionState =
        duration?.let {
            listOfNotNull(
                stringResource(
                    R.string.player_position_of,
                    Format.timecode(shown / 1_000.0),
                    Format.timecode(it / 1_000.0),
                ),
                chapter,
            ).joinMetadata()
        }
    Column(modifier = modifier.fillMaxWidth()) {
        if (scrubbing != null) {
            ScrubPreview(fraction = fraction, positionMs = shown, trickplay = playback.part?.trickplay)
        }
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
                    .chapterMarks(chapters, duration, BeamVideoColors.Backdrop)
                    .focusRequester(focus)
                    .then(if (LocalIsTelevision.current) Modifier.onPreviewKeyEvent(skipWithRemote) else Modifier)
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
            if (chapter != null) {
                Text(
                    text = chapter,
                    style = MaterialTheme.typography.labelSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false).padding(horizontal = BeamSpacing.Small),
                )
            }
            Text(
                text = duration?.let { Format.timecode(it / 1_000.0) } ?: "",
                style = MaterialTheme.typography.labelSmall,
            )
        }
    }
}

/** What the chapter at [index] is called: its own title, or its number. */
@Composable
internal fun chapterTitle(
    chapters: List<Chapter>,
    index: Int,
): String = chapters[index].title ?: stringResource(R.string.player_chapter_numbered, index + 1)

private fun RemoteAction.skipMs(): Long? =
    when (this) {
        RemoteAction.Rewind -> -PlayerViewModel.SKIP_BACK_MS
        RemoteAction.FastForward -> PlayerViewModel.SKIP_FORWARD_MS
        else -> null
    }
