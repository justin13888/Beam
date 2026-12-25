package dev.beam.android.ui

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.EntryPointAccessors
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.ffi.demo.DemoMode
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.widget.ContinueWatchingWidget
import dev.beam.android.widget.WidgetEntryPoint
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import uniffi.beam_client_core.SessionState
import javax.inject.Inject

/**
 * The demo (#615), from the connect screen and back: the real activity, view
 * models, navigation and demo, with fakes only where the viewer's own servers
 * would be.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "w400dp-h800dp-xhdpi")
class BeamAppDemoTest {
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

    @Inject
    lateinit var demo: DemoMode

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        refuseArtwork()
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    private fun forgetEveryServer() =
        runBlocking {
            servers.restore()
            servers.removeServer(Fixtures.server().id)
        }

    @Test
    fun `with no server, the demo opens every part of the app and leaves for the connect screen`() {
        forgetEveryServer()
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.onNodeWithText("Try the demo").performScrollTo().performClick()
            compose.waitForIdle()

            assertMarkedAsDemo()
            compose.onAllNodesWithText("Sintel").onFirst().assertExists()

            compose.openTab("Libraries")
            assertMarkedAsDemo()
            compose.openRow("Series")
            compose.onAllNodesWithText("Caminandes").onFirst().performClick()
            compose.waitForIdle()
            assertMarkedAsDemo()
            compose.onNodeWithContentDescription("Mark watched").assertExists()

            compose.openTab("Explore")
            compose.onAllNodesWithText("Big Buck Bunny").onFirst().assertExists()

            compose.openTab("Downloads")
            compose.onNodeWithText("Downloads are off in the demo").assertIsDisplayed()
            compose.onNodeWithText("Delete all downloads").assertDoesNotExist()

            compose.openTab("Settings")
            compose.openRow("Watch history")
            compose.onAllNodesWithText("Caminandes", substring = true).onFirst().assertExists()

            compose.openAdmin()
            assertMarkedAsDemo()
            compose.openRow("Fix matches and lock fields")
            compose.onAllNodesWithText("Sprite Fright", substring = true).onFirst().assertExists()

            compose.onNodeWithText("Leave demo").performClick()
            compose.waitForIdle()
            compose.onNodeWithText("Server address").assertExists()
            compose.onNodeWithText("Leave demo").assertDoesNotExist()
            assertFalse(demo.isActive.value)
            scenario.onActivity { activity ->
                activity.onBackPressedDispatcher.onBackPressed()
                assertTrue("nothing of the demo is left to go back to", activity.isFinishing)
            }
        }
    }

    @Test
    fun `signing out of the demo leaves it, and signs out of nothing else`() {
        enteringFromSettings {
            compose.openTab("Settings")
            compose.onNodeWithContentDescription("Sign out").performClick()
            compose.waitForIdle()

            compose.onNodeWithText("Try the demo").assertExists()
            assertFalse(demo.isActive.value)
            assertTrue(runBlocking { servers.activeServer() }?.state is SessionState.Authenticated)
        }
    }

    @Test
    fun `adding a server from the demo's settings leaves it for the connect screen`() {
        enteringFromSettings {
            compose.openTab("Settings")
            assertMarkedAsDemo()
            compose.openRow("Add")
            compose.waitForIdle()

            assertFalse(demo.isActive.value)
            compose.onNodeWithText("Server address").assertExists()
            compose.onNodeWithText("Leave demo").assertDoesNotExist()
        }
    }

    @Test
    fun `a signed-in viewer finds their own server again, with nothing of the demo on it`() {
        val movie = Fixtures.movie()
        catalog.details[movie.id] = Fixtures.movieDetail(movie)
        enteringFromSettings { scenario ->
            compose.onAllNodesWithText(movie.title).assertCountEquals(0)
            compose.onAllNodesWithText("Sintel").onFirst().assertExists()

            compose.onNodeWithText("Leave demo").performClick()
            compose.waitForIdle()
            scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
            compose.waitForIdle()

            compose.onAllNodesWithText(movie.title).onFirst().assertExists()
            compose.onAllNodesWithText("Sintel").assertCountEquals(0)
            compose.onNodeWithText("Leave demo").assertDoesNotExist()
        }
    }

    @Test
    fun `the server refusing the viewer's session does not end the demo`() {
        enteringFromSettings {
            servers.expire(Fixtures.server().id)
            compose.waitForIdle()
            assertMarkedAsDemo()

            compose.onNodeWithText("Leave demo").performClick()
            compose.waitForIdle()
            compose.onNodeWithText("Server address").assertExists()
        }
    }

    @Test
    fun `the widget lists the viewer's own titles while the demo is shown`() {
        val graph =
            EntryPointAccessors.fromApplication(RuntimeEnvironment.getApplication(), WidgetEntryPoint::class.java)
        demo.enter()

        val listed =
            runBlocking { ContinueWatchingWidget().entries(graph.serverRepository(), graph.playbackRepository()) }

        assertEquals(playback.continueWatchingRows.map { it.fileId }.take(3), listed.map { it.fileId })
    }

    /** Signed in to a server, opens the demo from the connect screen that adding a server shows. */
    private fun enteringFromSettings(inDemo: (ActivityScenario<MainActivity>) -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.openTab("Settings")
            compose.openRow("Add")
            compose.onNodeWithText("Try the demo").performScrollTo().performClick()
            compose.waitForIdle()
            inDemo(scenario)
        }
    }

    private fun assertMarkedAsDemo() {
        compose.onNodeWithText("Demo: sample data").assertIsDisplayed()
        compose.onNodeWithText("Leave demo").assertIsDisplayed()
    }
}
