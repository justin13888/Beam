package dev.beam.android.feature.player

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.focusable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

/** What a press on a television's remote does to the player. */
internal enum class RemoteAction {
    ShowControls,
    Rewind,
    FastForward,
    TogglePlayPause,
    Play,
    Pause,
    PlayNext,
}

/**
 * What [key] does, or null where it is left to whichever control the remote is
 * on.
 *
 * The media keys do what they say whatever is on screen. The arrows and the
 * centre button do something of their own only over the bare picture: with
 * [hasControls] they move between the controls and press them. An arrow
 * follows the seek bar, which in a right-to-left layout runs the other way.
 */
internal fun remoteAction(
    key: Key,
    hasControls: Boolean,
    isRightToLeft: Boolean,
): RemoteAction? =
    when (key) {
        Key.MediaPlayPause -> RemoteAction.TogglePlayPause
        Key.MediaPlay -> RemoteAction.Play
        Key.MediaPause -> RemoteAction.Pause
        Key.MediaRewind -> RemoteAction.Rewind
        Key.MediaFastForward -> RemoteAction.FastForward
        Key.MediaNext -> RemoteAction.PlayNext
        else -> if (hasControls) null else pictureAction(key, isRightToLeft)
    }

private fun pictureAction(
    key: Key,
    isRightToLeft: Boolean,
): RemoteAction? =
    when (key) {
        Key.DirectionCenter, Key.Enter, Key.NumPadEnter, Key.DirectionUp, Key.DirectionDown -> RemoteAction.ShowControls
        Key.DirectionLeft -> if (isRightToLeft) RemoteAction.FastForward else RemoteAction.Rewind
        Key.DirectionRight -> if (isRightToLeft) RemoteAction.Rewind else RemoteAction.FastForward
        else -> null
    }

/** What presses the control the remote is on. */
private val CentreKeys = setOf(Key.DirectionCenter, Key.Enter, Key.NumPadEnter)

/** Where in the player the remote can be put: the controls take these, and [playerRemote] chooses among them. */
@Stable
internal class PlayerFocus {
    /** The picture itself, which hears the remote while there is nothing else to be on. */
    val picture = FocusRequester()
    val playPause = FocusRequester()
    val scrubber = FocusRequester()
    val close = FocusRequester()
    val failureAction = FocusRequester()
    val playNext = FocusRequester()
    val skip = FocusRequester()

    /** How many keys have been pressed, each of which keeps the controls up a while longer. */
    var presses by mutableIntStateOf(0)

    /** Whether the controls came up for a seek, and so open on the seek bar. */
    var isSeeking = false

    /**
     * The key that brought the controls up, while it is still held. The rest
     * of that press is ignored: its repeats and release would otherwise go to
     * the button the remote has just been put on, and press it.
     */
    var openingKey: Key? = null
}

/**
 * Whether there is something besides the picture for the remote to be on. A
 * failure brings the controls up with it on a television, where the way out
 * would otherwise be out of reach.
 */
internal fun PlayerScreenState.hasControls(): Boolean = areControlsVisible || isOfferingNext || playback.error != null

/**
 * Drives the player from a television's remote.
 *
 * Over the bare picture the centre button brings the controls up on play or
 * pause, and left and right seek. The remote is put on what a viewer reaches
 * for first as each thing appears -- the offered episode, the skip button over
 * a bare picture, the way past a failure -- and back goes to the bare picture before it leaves. Leaving the
 * app pauses: a television has no notification to pause it from.
 *
 * Goes on the layout holding the whole player.
 */
@Composable
internal fun Modifier.playerRemote(
    state: PlayerScreenState,
    focus: PlayerFocus,
    viewModel: PlayerViewModel,
): Modifier {
    val isRightToLeft = LocalLayoutDirection.current == LayoutDirection.Rtl
    val hasControls = state.hasControls()
    val hasFailed = state.playback.error != null

    // Over the bare picture the skip button takes the centre button and
    // nothing else: the arrows still seek, or bring the controls up.
    val isSkipAlone = !hasControls && state.skip != null

    LaunchedEffect(hasControls, hasFailed, state.isOfferingNext, state.isSettingsOpen, isSkipAlone) {
        // The settings sheet is a window of its own, with its own focus.
        if (state.isSettingsOpen) return@LaunchedEffect
        withFrameNanos { }
        when {
            state.isOfferingNext -> focus.playNext.requestFocus()
            hasFailed -> if (!focus.failureAction.requestFocus()) focus.close.requestFocus()
            isSkipAlone -> focus.skip.requestFocus()
            !hasControls -> focus.picture.requestFocus()
            focus.isSeeking -> focus.scrubber.requestFocus()
            else -> focus.playPause.requestFocus()
        }
        focus.isSeeking = false
    }

    BackHandler(
        enabled = state.areControlsVisible && !hasFailed && !state.isOfferingNext,
    ) { viewModel.setControlsVisible(false) }

    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { viewModel.pause() }

    return this
        .onPreviewKeyEvent { event ->
            val isPress = event.type == KeyEventType.KeyDown
            if (isPress) focus.presses++
            // A key down that is not a repeat is a new press, whatever became
            // of the last one's release.
            if (isPress && event.nativeKeyEvent.repeatCount == 0) focus.openingKey = null
            if (event.key == focus.openingKey) {
                if (!isPress) focus.openingKey = null
                return@onPreviewKeyEvent true
            }
            if (isSkipAlone && event.key in CentreKeys) return@onPreviewKeyEvent false
            val action = remoteAction(event.key, hasControls, isRightToLeft) ?: return@onPreviewKeyEvent false
            if (isPress) {
                if (action == RemoteAction.ShowControls) focus.openingKey = event.key
                if (!hasControls) focus.isSeeking = action == RemoteAction.Rewind || action == RemoteAction.FastForward
                viewModel.onRemote(action)
            }
            true
        }.focusRequester(focus.picture)
        .focusable()
}

private fun PlayerViewModel.onRemote(action: RemoteAction) {
    when (action) {
        RemoteAction.ShowControls -> Unit
        RemoteAction.Rewind -> rewind()
        RemoteAction.FastForward -> fastForward()
        RemoteAction.TogglePlayPause -> togglePlayPause()
        RemoteAction.Play -> resume()
        RemoteAction.Pause -> pause()
        RemoteAction.PlayNext -> playNext()
    }
    // Whatever was pressed, the viewer sees what it did.
    setControlsVisible(true)
}
