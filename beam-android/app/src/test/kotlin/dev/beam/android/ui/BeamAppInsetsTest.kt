package dev.beam.android.ui

import android.graphics.Rect
import android.view.SurfaceView
import android.view.ViewGroup
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.core.graphics.Insets
import androidx.core.view.descendants
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import javax.inject.Inject

/**
 * Every screen but the player keeps clear of the system bars and cutouts the
 * app draws behind (#573).
 *
 * The real activity, sent the insets a device would send: Robolectric's own
 * window has none, so a screen that ignores them looks right until it is given
 * some. Every window here is `mdpi`, so a dp is a pixel. Positions are
 * compared before and after the insets arrive, so an inset applied twice --
 * by the shell and by a screen -- fails as surely as one not applied. That a
 * list's last row clears the navigation bar is BeamAppListEndsTest's.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class BeamAppInsetsTest {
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

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        refuseArtwork()
        catalog.libraryList = listOf(Fixtures.library(name = FIRST_LIBRARY))
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    @Config(qualifiers = PHONE)
    fun `on a phone the first row starts below the status bar`() = assertFirstRowClearsStatusBar()

    @Test
    @Config(qualifiers = TABLET)
    fun `on a tablet the first row starts below the status bar`() = assertFirstRowClearsStatusBar()

    @Test
    @Config(qualifiers = PHONE_SIDEWAYS)
    fun `on a phone held sideways a row is clear of a cutout at either end`() =
        launch { scenario ->
            openLibraries()
            val before = firstRow().bounds()

            scenario.dispatch(insets(cutout = Insets.of(CUTOUT, 0, CUTOUT, 0)))
            compose.waitForIdle()

            assertEquals(before.left + CUTOUT, firstRow().bounds().left)
            assertEquals(before.right - CUTOUT, firstRow().bounds().right)
        }

    @Test
    @Config(qualifiers = TABLET)
    fun `on a tablet a cutout the rail already clears moves the list only once`() =
        launch { scenario ->
            openLibraries()
            val before = firstRow().bounds()

            scenario.dispatch(insets(cutout = Insets.of(CUTOUT, 0, 0, 0)))
            compose.waitForIdle()

            assertEquals(before.left + CUTOUT, firstRow().bounds().left)
        }

    @Test
    @Config(qualifiers = TABLET)
    fun `beside a rail a list still reaches the bottom of the window`() =
        launch { scenario ->
            openLibraries()
            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            assertEquals(
                scenario.windowBounds().bottom,
                compose
                    .onAllNodes(hasScrollAction())
                    .onFirst()
                    .bounds()
                    .bottom,
            )
        }

    @Test
    @Config(qualifiers = PHONE)
    fun `sign-in is clear of the system bars at both ends`() {
        runBlocking {
            servers.restore().forEach { servers.removeServer(it.id) }
            // More than fit, so the list of them runs as far down as it may.
            repeat(SERVERS_TO_OVERFLOW) { servers.addServer("https://server-$it.test", displayName = null) }
        }
        launch { scenario ->
            val heading = compose.onNodeWithText("Connect to your Beam server")
            val list = compose.onNode(hasScrollAction())
            val headingBefore = heading.bounds()
            val listBefore = list.bounds()

            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            assertEquals(headingBefore.top + STATUS_BAR, heading.bounds().top)
            assertEquals(listBefore.bottom - NAVIGATION_BAR, list.bounds().bottom)
        }
    }

    @Test
    @Config(qualifiers = PHONE)
    fun `the player's picture fills the window under the system bars`() {
        val movie = Fixtures.movie(title = "Resumed")
        playback.continueWatchingRows = listOf(Fixtures.continueWatching(media = movie))
        launch { scenario ->
            compose.onAllNodesWithText("Resumed").onFirst().performClick()
            compose.waitForIdle()
            val close = compose.onNodeWithContentDescription("Close the player")
            val closeBefore = close.bounds()

            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            assertEquals(scenario.windowBounds(), scenario.pictureBounds())
            // The insets did arrive: the controls keep clear of them.
            assertEquals(closeBefore.top + STATUS_BAR, close.bounds().top)
        }
    }

    private fun assertFirstRowClearsStatusBar() =
        launch { scenario ->
            openLibraries()
            val before = firstRow().bounds()

            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            assertEquals(before.top + STATUS_BAR, firstRow().bounds().top)
        }

    private fun launch(check: (ActivityScenario<MainActivity>) -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.waitForIdle()
            check(scenario)
        }
    }

    private fun openLibraries() {
        compose.onAllNodesWithText("Libraries").onFirst().performClick()
        compose.waitForIdle()
    }

    private fun firstRow() = compose.onNodeWithText(FIRST_LIBRARY)

    /** Where the platform view the video is drawn on sits in the window. */
    private fun ActivityScenario<MainActivity>.pictureBounds(): Rect =
        boundsOf { decor -> (decor as ViewGroup).descendants.single { it is SurfaceView } }

    private companion object {
        const val FIRST_LIBRARY = "Cinema"
        const val SERVERS_TO_OVERFLOW = 30

        const val PHONE = "w400dp-h800dp-mdpi"
        const val PHONE_SIDEWAYS = "w800dp-h400dp-land-mdpi"
        const val TABLET = "w1280dp-h800dp-land-mdpi"

        const val CUTOUT = 40
    }
}
