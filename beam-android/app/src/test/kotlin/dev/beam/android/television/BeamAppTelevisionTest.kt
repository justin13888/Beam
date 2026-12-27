package dev.beam.android.television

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
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.HistoryPage
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection
import javax.inject.Inject
import kotlin.math.abs

/** The app's screens and the ways between them on a television, driven by the remote (#65). */
@HiltAndroidTest
@OptIn(ExperimentalRoborazziApi::class)
class BeamAppTelevisionTest : TelevisionAppTest() {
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
    fun `the search is cleared with the remote, which stays on the field`() =
        onTelevision {
            openTab("Explore")
            press(Key.DirectionUp)
            press(Key.DirectionUp)
            val field = compose.onNode(hasSetTextAction())
            field.performTextInput("arr")
            settle()

            press(Key.DirectionRight)
            press(Key.DirectionCenter)

            field.assertIsFocused().assert(!hasText("arr"))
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
}
