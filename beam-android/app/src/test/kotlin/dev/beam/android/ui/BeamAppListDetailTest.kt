package dev.beam.android.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import uniffi.beam_client_core.HistoryPage
import java.util.TimeZone
import javax.inject.Inject

/**
 * Libraries and settings lay their detail beside the list on a wide window,
 * and over it on a compact one, from the one back stack (#533).
 *
 * The real activity, navigation and view models, with the core replaced by
 * the fakes in `dev.beam.android.di`. Each test is run at a window size set by
 * its own `@Config`: a tablet held sideways is the expanded width class, a
 * phone held upright the compact one. What is asserted is what the viewer
 * sees and what back does with it, so a layout that kept the panes but broke
 * back -- or stacked one detail on another -- fails here.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class BeamAppListDetailTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var catalog: FakeCatalogRepository

    @Inject
    lateinit var playback: FakePlaybackRepository

    @Inject
    lateinit var preferences: FakePreferencesRepository

    private val zone: TimeZone = TimeZone.getDefault()

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        // No fetchers, so every poster fails locally rather than reaching for
        // a server that does not exist.
        refuseArtwork()
        // Screens show dates in the device's zone; the reference must not
        // depend on the host's.
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
        // Beam's own palette: a wallpaper's is the platform's to change, and
        // the references would change with it.
        runBlocking { preferences.update { it.copy(paletteSource = PaletteSource.Brand) } }
        playback.continueWatchingRows = emptyList()
        playback.historyPage = HistoryPage(emptyList(), 0uL, endCursor = null, hasNextPage = false)
        catalog.libraryList =
            listOf(
                Fixtures.library(id = FILMS, name = "Cinema"),
                Fixtures.library(id = SERIES, name = "Television"),
            )
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() {
        SingletonImageLoader.reset()
        TimeZone.setDefault(zone)
    }

    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    @Config(qualifiers = TABLET)
    fun `on a wide window a library opens beside the list, and back returns to the list alone`() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.onAllNodesWithText("Libraries").onFirst().chooseWithoutTouch()
            compose.waitForIdle()
            compose.onNodeWithText(CHOOSE_A_LIBRARY).assertIsDisplayed()

            compose.onNodeWithText("Television").chooseWithoutTouch()
            compose.waitForIdle()

            compose.onNodeWithText("Cinema").assertIsDisplayed()
            compose.onAllNodesWithText(TITLE).onFirst().assertIsDisplayed()
            assertNoNodeWithText(CHOOSE_A_LIBRARY)
            assertEquals(SERIES, catalog.browseCalls.last().libraryId)
            captureScreenRoboImage("src/test/screenshots/app-libraries-detail-tablet.png")

            // A second library replaces the first in the pane rather than
            // stacking on it: one back leaves the list alone again.
            compose.onNodeWithText("Cinema").performClick()
            compose.waitForIdle()
            assertEquals(FILMS, catalog.browseCalls.last().libraryId)

            pressBack(scenario, expectFinishing = false)
            compose.onNodeWithText(CHOOSE_A_LIBRARY).assertIsDisplayed()
            compose.onNodeWithText("Television").assertIsDisplayed()
            assertNoNodeWithText(TITLE)

            pressBack(scenario, expectFinishing = true)
        }
    }

    @Test
    @Config(qualifiers = PHONE)
    fun `on a compact window a library replaces the list, and back returns to it`() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.onAllNodesWithText("Libraries").onFirst().performClick()
            compose.waitForIdle()
            assertNoNodeWithText(CHOOSE_A_LIBRARY)

            compose.onNodeWithText("Television").performClick()
            compose.waitForIdle()

            compose.onAllNodesWithText(TITLE).onFirst().assertIsDisplayed()
            assertNoNodeWithText("Cinema")

            pressBack(scenario, expectFinishing = false)
            compose.onNodeWithText("Cinema").assertIsDisplayed()
            assertNoNodeWithText(TITLE)
        }
    }

    @Test
    @Config(qualifiers = TABLET)
    fun `a library open beside the list stays open when the window narrows, with the list behind it`() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.onAllNodesWithText("Libraries").onFirst().performClick()
            compose.onNodeWithText("Television").performClick()
            compose.waitForIdle()
            compose.onNodeWithText("Cinema").assertIsDisplayed()

            // Folded, or resized into split screen, to the compact class --
            // and the activity rebuilt from its saved state, the harshest
            // way that can happen.
            RuntimeEnvironment.setQualifiers(PHONE)
            scenario.recreate()
            compose.waitForIdle()

            compose.onAllNodesWithText(TITLE).onFirst().assertIsDisplayed()
            assertNoNodeWithText("Cinema")
            assertEquals(SERIES, catalog.browseCalls.last().libraryId)

            pressBack(scenario, expectFinishing = false)
            compose.onNodeWithText("Cinema").assertIsDisplayed()
            assertNoNodeWithText(CHOOSE_A_LIBRARY)
        }
    }

    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    @Config(qualifiers = TABLET)
    fun `on a wide window watch history opens beside settings, and back closes it`() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.onAllNodesWithText("Settings").onFirst().chooseWithoutTouch()
            compose.waitForIdle()
            assertNoNodeWithText(NOTHING_WATCHED)

            compose.onNodeWithText("Watch history").chooseWithoutTouch()
            compose.waitForIdle()

            compose.onNodeWithText(NOTHING_WATCHED).assertIsDisplayed()
            compose.onNodeWithText("Watch history").assertIsDisplayed()
            captureScreenRoboImage("src/test/screenshots/app-settings-detail-tablet.png")

            pressBack(scenario, expectFinishing = false)
            assertNoNodeWithText(NOTHING_WATCHED)
            compose.onNodeWithText("Watch history").assertIsDisplayed()
        }
    }

    /**
     * Clicks as a screen reader does, for what a screenshot follows.
     *
     * A touch leaves a ripple behind, which the renderer animates by the
     * host's clock (robolectric/robolectric#11973), so a capture would hold it
     * at a different point on every run.
     */
    private fun SemanticsNodeInteraction.chooseWithoutTouch() {
        performSemanticsAction(SemanticsActions.OnClick)
    }

    private fun pressBack(
        scenario: ActivityScenario<MainActivity>,
        expectFinishing: Boolean,
    ) {
        scenario.onActivity { activity ->
            activity.onBackPressedDispatcher.onBackPressed()
            assertEquals("back leaves the app", expectFinishing, activity.isFinishing)
        }
        compose.waitForIdle()
    }

    private fun assertNoNodeWithText(text: String) {
        val nodes = compose.onAllNodesWithText(text).fetchSemanticsNodes()
        assertTrue("nothing reads \"$text\", but ${nodes.size} nodes do", nodes.isEmpty())
    }

    private companion object {
        const val FILMS = "library-films"
        const val SERIES = "library-series"
        const val CHOOSE_A_LIBRARY = "Choose a library"
        const val NOTHING_WATCHED = "Nothing watched yet"

        /** The first title the fake catalog lists in a library. */
        val TITLE: String =
            Fixtures
                .page()
                .items
                .first()
                .title

        /** The screenshot matrix's tablet: the expanded width class. */
        const val TABLET = "w1280dp-h800dp-mdpi"

        /** The screenshot matrix's phone: the compact width class. */
        const val PHONE = "w400dp-h800dp-mdpi"
    }
}
