package dev.beam.android.feature.player

import android.app.Application
import android.content.pm.PackageManager
import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.swipeDown
import androidx.lifecycle.Lifecycle
import androidx.media3.exoplayer.ExoPlayer
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.media.session.PlayerProvider
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.setScreen
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.ExternalResource
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowDialog

/** The player on a television, driven by the remote's keys alone (#65). */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w960dp-h540dp-xhdpi")
class PlayerRemoteTest {
    /** Before the activity opens, which is when a window learns whether it is in touch mode. */
    @get:Rule(order = 0)
    val television =
        object : ExternalResource() {
            override fun before() {
                val application = ApplicationProvider.getApplicationContext<Application>()
                shadowOf(application.packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
                InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
            }
        }

    @get:Rule(order = 1)
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val exoPlayer: ExoPlayer by lazy { ExoPlayer.Builder(RuntimeEnvironment.getApplication()).build() }
    private val player = FakeBeamPlayer()
    private val preferences = FakePreferencesRepository()
    private lateinit var model: PlayerViewModel

    @After
    fun tearDown() = exoPlayer.release()

    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the controls open on pause, and the centre button pauses`() {
        play()
        control("Pause").assertIsFocused()
        // Before anything is pressed: a press leaves a ripple, which the
        // renderer animates by the host's clock.
        captureScreenRoboImage("src/test/screenshots/player-television.png")

        press(Key.DirectionCenter)

        assertFalse(player.state.value.isPlaying)
        control("Play").assertIsFocused()
    }

    @Test
    fun `over the bare picture the centre button brings the controls up and leaves the film playing`() {
        play()
        hideControls()

        press(Key.DirectionCenter)

        control("Pause").assertIsFocused()
        assertTrue(player.state.value.isPlaying)
    }

    @Test
    fun `over the bare picture an arrow seeks, and the next goes on seeking from the seek bar`() {
        play()
        player.showDuration(DURATION_MS)
        hideControls()

        press(Key.DirectionRight)
        assertEquals(listOf(30_000L), player.seeks)
        compose.onNodeWithContentDescription("Playback position").assertIsFocused()

        press(Key.DirectionRight)
        assertEquals("one more skip, from where the film is", 30_000.0, player.seeks.last().toDouble(), 100.0)
        assertEquals(2, player.seeks.size)
        press(Key.DirectionLeft)
        assertEquals("back by the shorter skip", 20_000.0, player.seeks.last().toDouble(), 100.0)
    }

    @Test
    fun `an arrow held on the seek bar seeks once, when it is let go`() {
        play()
        player.showDuration(DURATION_MS)
        hideControls()
        press(Key.DirectionRight)
        val before = player.seeks.size

        compose.onRoot().performKeyInput {
            keyDown(Key.DirectionRight)
            // Past the wait before a held key repeats, and several repeats on.
            advanceEventTime(1_000)
        }
        compose.waitForIdle()
        assertEquals("seeks while held", before, player.seeks.size)
        compose.onRoot().performKeyInput { keyUp(Key.DirectionRight) }
        compose.waitForIdle()

        assertEquals("seeks once let go", before + 1, player.seeks.size)
        assertTrue("it ran on while held", player.seeks.last() > 60_000L)
    }

    @Test
    fun `the media keys work whatever is on screen`() {
        play()
        press(Key.MediaPlayPause)
        assertFalse(player.state.value.isPlaying)
        press(Key.MediaPlay)
        assertTrue(player.state.value.isPlaying)
        hideControls()
        press(Key.MediaRewind)
        press(Key.MediaFastForward)
        assertEquals(listOf(-10_000L, 30_000L), player.seeks)
        press(Key.MediaPause)
        assertFalse(player.state.value.isPlaying)
    }

    @Test
    fun `back clears the picture before it leaves`() {
        play()

        back()

        compose.onNodeWithContentDescription("Close the player").assertDoesNotExist()
        assertFalse("the first back stays in the player", compose.activity.isFinishing)

        back()
        assertTrue("the second is the player's own way out", compose.activity.isFinishing)
    }

    @Test
    fun `the settings open in full, the remote reaches the last of them, and back closes them`() {
        val settings = isRoot() and hasAnyDescendant(hasText("Subtitles"))
        play()
        press(Key.DirectionUp)
        press(Key.DirectionRight)
        control("Playback settings").assertIsFocused()

        press(Key.DirectionCenter)
        compose.onNode(hasText("Off") and hasClickAction()).assertIsFocused()
        // What a scroll inside the sheet would otherwise do on a device, where
        // it stops the sheet half open (see BeamBottomSheet).
        compose.onNodeWithText("Subtitles").performTouchInput { swipeDown(endY = bottom + 2_000f) }
        compose.waitForIdle()
        compose.onNodeWithText("Subtitles").assertIsDisplayed()

        repeat(PLAYBACK_SPEEDS.size) { press(Key.DirectionDown, on = settings) }
        compose.onNodeWithText("${PLAYBACK_SPEEDS.last()}x").assertIsFocused().assertIsDisplayed()

        // The sheet is a window of its own, and back goes to it.
        compose.runOnUiThread {
            (ShadowDialog.getLatestDialog() as ComponentDialog)
                .onBackPressedDispatcher
                .onBackPressed()
        }
        compose.waitForIdle()
        compose.onNodeWithText("Subtitles").assertDoesNotExist()
        assertFalse("back closes only the settings", compose.activity.isFinishing)
    }

    @Test
    fun `the offered episode takes the remote`() {
        runBlocking { preferences.update { it.copy(autoPlayNext = false) } }
        play()
        hideControls()

        player.finish()
        compose.waitForIdle()
        compose.onNode(hasContentDescription("Play ", substring = true) and hasText("Play")).assertIsFocused()

        press(Key.DirectionCenter)
        assertEquals("file-2", player.played.last().fileId)
    }

    @Test
    fun `a failure takes the remote to the way out`() {
        play()
        hideControls()

        player.fail()
        compose.waitForIdle()

        control("Close the player").assertIsFocused()
    }

    @Test
    fun `leaving the app pauses`() {
        play()

        compose.activityRule.scenario.moveToState(Lifecycle.State.CREATED)

        assertFalse(player.state.value.isPlaying)
    }

    private fun play() {
        model =
            viewModel(
                player = player,
                preferences = preferences,
                playerProvider =
                    object : PlayerProvider {
                        override fun exoPlayer(): ExoPlayer = exoPlayer
                    },
            )
        compose.setScreen { PlayerRoute(request = request(), onClose = {}, viewModel = model) }
        compose.waitForIdle()
    }

    /** As the wait does; the tests' clock runs only while there is something to wait for. */
    private fun hideControls() {
        model.setControlsVisible(false)
        compose.waitForIdle()
    }

    private fun control(description: String) = compose.onNode(hasContentDescription(description) and hasClickAction())

    private fun press(
        key: Key,
        on: SemanticsMatcher = isRoot(),
    ) {
        compose.onNode(on).performKeyInput { pressKey(key) }
        compose.waitForIdle()
    }

    private fun back() {
        compose.activityRule.scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private companion object {
        const val DURATION_MS = 6_300_000L
    }
}
