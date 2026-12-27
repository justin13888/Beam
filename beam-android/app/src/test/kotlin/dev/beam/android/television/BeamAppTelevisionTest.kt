package dev.beam.android.television

import android.app.Application
import android.content.pm.PackageManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.pressKey
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.DeviceLoginEnding
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.ui.allowLocalNetwork
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection
import javax.inject.Inject
import kotlin.math.abs

/**
 * The app on a television, driven by nothing but a remote's keys (#65).
 *
 * The real activity, navigation and view models, with the core replaced by the
 * fakes in `dev.beam.android.di`, on a 960x540dp screen of a device that says
 * it is a television. Every step is a key press, and what is asserted is what
 * the remote is on -- so a screen that opens with it nowhere, or that loses it
 * on the way back, fails here.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "w960dp-h540dp-xhdpi")
@OptIn(ExperimentalTestApi::class, ExperimentalRoborazziApi::class)
class BeamAppTelevisionTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var servers: FakeServerRepository

    @Inject
    lateinit var catalog: FakeCatalogRepository

    @Inject
    lateinit var playback: FakePlaybackRepository

    private val films =
        listOf("Arrival", "Heat", "Alien", "Ran", "Stalker", "Metropolis", "Vertigo", "Playtime")
            .map { Fixtures.movie(id = "id-$it", title = it) }

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        refuseArtwork()
        becomeTelevision()
        playback.continueWatchingRows = emptyList()
        catalog.pages = listOf(Fixtures.page(items = films))
        films.forEach { catalog.details[it.id] = Fixtures.movieDetail(it) }
        playback.selection =
            SourceSelection(
                source = Fixtures.source(),
                playability = Playability.Hardware,
                audioTrackIndex = null,
                reason = SelectionReason.Highest,
                rejected = emptyList(),
            )
        catalog.libraryList = listOf(Fixtures.library(id = "films", name = "Cinema"))
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `home opens with the remote on the first title, and the rows are one press apart`() =
        onTelevision {
            tile("Arrival").assertIsFocused()

            press(Key.DirectionRight)
            tile("Heat").assertIsFocused()

            // The rows below hold the same titles, so it is the row that is
            // told apart: down and up again lands where it left.
            press(Key.DirectionDown)
            press(Key.DirectionUp)
            tile("Heat").assertIsFocused()
        }

    @Test
    fun `back from a title returns the remote to the tile that opened it`() =
        onTelevision { scenario ->
            press(Key.DirectionRight)
            press(Key.DirectionRight)
            press(Key.DirectionCenter)
            compose.onNode(hasText("Play") and hasClickAction()).assertIsFocused()

            back(scenario)

            tile("Alien").assertIsFocused()
        }

    @Test
    fun `left of the content are the tabs, without downloads, entered at the one in use`() =
        onTelevision {
            openTab("Explore")
            tile("Arrival").assertIsFocused()

            press(Key.DirectionLeft)

            tab("Explore").assertIsFocused()
            assertEquals(0, compose.onAllNodesWithText("Downloads").fetchSemanticsNodes().size)
        }

    @Test
    fun `a library opens over the list, and back returns the remote to it`() =
        onTelevision { scenario ->
            openTab("Libraries")
            compose.onNode(hasText("Cinema") and hasClickAction()).assertIsFocused()

            press(Key.DirectionCenter)

            assertEquals(
                "the list is not left beside the library",
                0,
                compose.onAllNodesWithText("Cinema").fetchSemanticsNodes().size,
            )
            tile("Arrival").assertIsFocused()

            back(scenario)
            compose.onNode(hasText("Cinema") and hasClickAction()).assertIsFocused()
        }

    @Test
    fun `results that change under the search field leave the remote on it`() =
        onTelevision {
            openTab("Explore")
            press(Key.DirectionUp)
            press(Key.DirectionUp)
            val field = compose.onNode(hasSetTextAction())
            field.assertIsFocused()

            // Nothing matches, and then something does: the grid is new.
            catalog.pages = listOf(Fixtures.page(items = emptyList()))
            field.performTextInput("zz")
            settle()
            catalog.pages = listOf(Fixtures.page(items = films))
            field.performTextInput("y")
            settle()

            tile("Arrival").assertExists()
            field.assertIsFocused()
        }

    @Test
    fun `settings open on the server in use, without what a television has no use for`() =
        onTelevision {
            openTab("Settings")

            compose.onNode(isFocused()).assert(hasText(Fixtures.server().displayName))
            val rows = compose.onNode(hasScrollToNodeAction())
            rows.performScrollToNode(hasText("Play the next episode automatically"))
            for (absent in listOf("Administration", "Colour", "Download without Wi-Fi")) {
                assertTrue(
                    "$absent is not on a television",
                    runCatching { rows.performScrollToNode(hasText(absent)) }.isFailure,
                )
            }
        }

    @Test
    fun `sign-in starts on the address, and shows a code to approve elsewhere`() {
        runBlocking { servers.logout(Fixtures.server().id) }
        servers.deviceLogin = DeviceLoginEnding.Unanswered
        onTelevision {
            val field = compose.onNode(hasSetTextAction())
            field.assertIsFocused()
            captureScreenRoboImage("src/test/screenshots/television-sign-in.png")

            field.performTextInput("beam.test")
            press(Key.DirectionDown)
            press(Key.DirectionCenter)

            compose.onNodeWithText("BCDF-GHJK").assertIsDisplayed()
            compose.onNode(hasText("Cancel") and hasClickAction()).assertIsFocused()
            captureScreenRoboImage("src/test/screenshots/television-device-code.png")
        }
    }

    @Test
    fun `the main screens`() =
        onTelevision {
            captureScreenRoboImage("src/test/screenshots/television-home.png")
            chooseWithoutPress()
            captureScreenRoboImage("src/test/screenshots/television-title.png")
            back(it)
            openTab("Explore", ::chooseWithoutPress)
            captureScreenRoboImage("src/test/screenshots/television-explore.png")
            openTab("Settings", ::chooseWithoutPress)
            captureScreenRoboImage("src/test/screenshots/television-settings.png")
        }

    private fun onTelevision(steps: (ActivityScenario<MainActivity>) -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            settle()
            steps(scenario)
        }
    }

    private fun openTab(
        label: String,
        choose: () -> Unit = { press(Key.DirectionCenter) },
    ) {
        // Left from wherever the remote is, which is at most a row's width.
        repeat(films.size) { if (!isOnRail()) press(Key.DirectionLeft) }
        val tabs = listOf("Home", "Libraries", "Explore", "Settings")
        val from = tabs.indexOfFirst { tab(it).isOn() }
        val to = tabs.indexOf(label)
        repeat(abs(to - from)) { press(if (to > from) Key.DirectionDown else Key.DirectionUp) }
        tab(label).assertIsFocused()
        choose()
    }

    private fun isOnRail() = listOf("Home", "Libraries", "Explore", "Settings").any { tab(it).isOn() }

    private fun SemanticsNodeInteraction.isOn() =
        fetchSemanticsNode().config.getOrNull(SemanticsProperties.Focused) == true

    private fun tab(label: String) = compose.onNode(hasText(label) and isSelectable())

    /** The first tile naming [title]: home lists the same ones in two rows. */
    private fun tile(title: String) =
        compose.onAllNodes(hasContentDescription(title, substring = true) and hasClickAction()).onFirst()

    private fun press(key: Key) {
        compose.onRoot().performKeyInput { pressKey(key) }
        settle()
    }

    private fun back(scenario: ActivityScenario<MainActivity>) {
        scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        settle()
    }

    private fun settle() = compose.waitForIdle()

    /**
     * Chooses what the remote is on without a press, for what a screenshot
     * follows. A press leaves a ripple behind, which the renderer animates by
     * the host's clock (robolectric/robolectric#11973), so a capture would
     * hold it at a different point on every run.
     */
    private fun chooseWithoutPress() {
        compose.onNode(isFocused()).performSemanticsAction(SemanticsActions.OnClick)
        settle()
    }

    private fun becomeTelevision() {
        val application = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(application.packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
        // A television has no touchscreen, and a control takes the remote only
        // outside touch mode.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
    }
}
