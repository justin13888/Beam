package dev.beam.android.feature.player

import androidx.compose.ui.input.key.Key
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** Which keys the player takes for itself, and which it leaves to the control the remote is on. */
@RunWith(RobolectricTestRunner::class)
class RemoteActionTest {
    @Test
    fun `an arrow follows the seek bar's direction`() {
        assertEquals(RemoteAction.Rewind, overPicture(Key.DirectionLeft))
        assertEquals(RemoteAction.FastForward, overPicture(Key.DirectionRight))
        assertEquals(RemoteAction.FastForward, overPicture(Key.DirectionLeft, isRightToLeft = true))
        assertEquals(RemoteAction.Rewind, overPicture(Key.DirectionRight, isRightToLeft = true))
    }

    @Test
    fun `with controls up only the media keys are taken`() {
        val navigation =
            listOf(
                Key.DirectionCenter,
                Key.Enter,
                Key.DirectionUp,
                Key.DirectionDown,
                Key.DirectionLeft,
                Key.DirectionRight,
            )
        assertEquals(
            emptyList<Key>(),
            navigation.filter { remoteAction(it, hasControls = true, isRightToLeft = false) != null },
        )
        val media =
            listOf(
                Key.MediaPlayPause,
                Key.MediaPlay,
                Key.MediaPause,
                Key.MediaRewind,
                Key.MediaFastForward,
                Key.MediaNext,
            )
        assertEquals(
            media.map { overPicture(it) },
            media.map { remoteAction(it, hasControls = true, isRightToLeft = false) },
        )
    }

    @Test
    fun `the next key asks for the next episode`() {
        assertEquals(RemoteAction.PlayNext, overPicture(Key.MediaNext))
    }

    @Test
    fun `back and volume are nobody's here`() {
        assertEquals(null, overPicture(Key.Back))
        assertEquals(null, overPicture(Key.VolumeUp))
    }

    private fun overPicture(
        key: Key,
        isRightToLeft: Boolean = false,
    ) = remoteAction(key, hasControls = false, isRightToLeft)
}
