package dev.beam.android.feature.player

import android.app.Application
import android.content.pm.PackageManager
import androidx.activity.ComponentActivity
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.media3.exoplayer.ExoPlayer
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import dev.beam.android.core.media.session.PlayerProvider
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.setScreen
import org.junit.After
import org.junit.Rule
import org.junit.rules.ExternalResource
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The player's own route on a television, and a remote to drive it with. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w960dp-h540dp-xhdpi")
abstract class TelevisionPlayerTest {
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
    internal val player = FakeBeamPlayer()
    internal val preferences = FakePreferencesRepository()
    private lateinit var model: PlayerViewModel

    @After
    fun tearDown() = exoPlayer.release()

    internal fun play() {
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
    internal fun hideControls() {
        model.setControlsVisible(false)
        compose.waitForIdle()
    }

    internal fun control(description: String): SemanticsNodeInteraction =
        compose.onNode(hasContentDescription(description) and hasClickAction())

    internal fun press(
        key: Key,
        on: SemanticsMatcher = isRoot(),
    ) {
        compose.onNode(on).performKeyInput { pressKey(key) }
        compose.waitForIdle()
    }

    internal fun back() {
        compose.activityRule.scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }
}
