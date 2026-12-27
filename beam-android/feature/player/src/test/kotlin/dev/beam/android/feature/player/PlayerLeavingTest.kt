package dev.beam.android.feature.player

import android.content.pm.PackageManager
import androidx.compose.ui.input.key.Key
import androidx.lifecycle.Lifecycle
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.Shadows.shadowOf

/** The ways out of the player on a television: back, and leaving the app (#65). */
class PlayerLeavingTest : TelevisionPlayerTest() {
    @Test
    fun `back clears the picture before it leaves`() {
        play()

        assertSecondBackLeaves()
    }

    @Test
    fun `back clears the picture before it leaves while paused too`() {
        play()
        press(Key.MediaPause)

        assertSecondBackLeaves()
    }

    @Test
    fun `leaving the app pauses`() {
        play()

        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)

        assertFalse(player.state.value.isPlaying)
    }

    /** In a window the activity is not stopped, so nothing would pause the film. */
    @Test
    fun `leaving the app does not shrink the film into a window`() {
        shadowOf(compose.activity.packageManager)
            .setSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE, true)
        play()

        assertTrue(player.state.value.isPlaying)
        val entersOnItsOwn = shadowOf(compose.activity).pictureInPictureParams?.isAutoEnterEnabled
        assertTrue("picture-in-picture is armed", entersOnItsOwn != true)
    }

    private fun assertSecondBackLeaves() {
        back()

        control("Close the player").assertDoesNotExist()
        assertFalse("the first back stays in the player", compose.activity.isFinishing)

        back()
        assertTrue("the second is the player's own way out", compose.activity.isFinishing)
    }
}
