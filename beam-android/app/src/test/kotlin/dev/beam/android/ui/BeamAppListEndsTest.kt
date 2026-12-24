package dev.beam.android.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.AdminFixtures
import dev.beam.android.core.testing.FakeAdminRepository
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.HistoryPage
import javax.inject.Inject
import kotlin.math.roundToInt

/**
 * A list runs under the system navigation bar, but its last row scrolls clear
 * of it (#579). Messages at the bottom are BeamAppMessagesTest's.
 *
 * The real activity, sent the insets a device would send, as in
 * [BeamAppInsetsTest]. Beside a rail nothing else keeps a list clear; on a
 * phone the app's own navigation bar does, so there must be no second gap.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class BeamAppListEndsTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var catalog: FakeCatalogRepository

    @Inject
    lateinit var playback: FakePlaybackRepository

    @Inject
    lateinit var admin: FakeAdminRepository

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        refuseArtwork()
        fillEveryList()
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    @Config(qualifiers = TABLET)
    fun `beside a rail a list's last row scrolls clear of the navigation bar`() {
        launch { scenario ->
            openLibraries()
            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            scrollToEnd()

            val lastRow = compose.onNodeWithText(libraries.last().name).bounds()
            val clearOf = scenario.windowBounds().bottom - NAVIGATION_BAR
            assertTrue("$lastRow ends above $clearOf", lastRow.bottom <= clearOf)
        }
    }

    @Test
    @Config(qualifiers = TABLET_SPLIT)
    fun `beside a rail every list makes room for the navigation bar once`() {
        everyList.forEach { (name, open) ->
            launch { scenario ->
                open()
                val before = roomAfterLastRow(name)

                scenario.dispatch(SYSTEM_BARS)
                compose.waitForIdle()

                assertEquals(name, before + NAVIGATION_BAR, roomAfterLastRow(name))
            }
        }
    }

    @Test
    @Config(qualifiers = PHONE)
    fun `on a phone no list leaves a gap above the app's navigation bar`() {
        everyList.forEach { (name, open) ->
            launch { scenario ->
                open()
                val before = roomAfterLastRow(name)

                scenario.dispatch(SYSTEM_BARS)
                compose.waitForIdle()

                assertEquals(name, before, roomAfterLastRow(name))
            }
        }
    }

    @Test
    @Config(qualifiers = TABLET_SPLIT)
    fun `the keyboard adds no room of its own after a list's last row`() {
        launch { scenario ->
            compose.openTab("Explore")
            val before = roomAfterLastRow("explore")

            scenario.dispatch(SYSTEM_BARS_AND_KEYBOARD)
            compose.waitForIdle()

            assertEquals(before + NAVIGATION_BAR, roomAfterLastRow("explore"))
        }
    }

    private fun launch(check: (ActivityScenario<MainActivity>) -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.waitForIdle()
            check(scenario)
        }
    }

    private fun openLibraries() = compose.openTab("Libraries")

    private fun openTitle() = compose.openRow(title.title)

    /**
     * Every list the app can show under this suite's fakes, and how a viewer
     * gets to it. Downloads is not here: the fake device holds none.
     */
    private val everyList: List<Pair<String, () -> Unit>> =
        listOf(
            "home" to {},
            "a title" to ::openTitle,
            "libraries" to ::openLibraries,
            "a library" to {
                openLibraries()
                compose.openRow(libraries.last().name)
            },
            "explore" to { compose.openTab("Explore") },
            "settings" to { compose.openTab("Settings") },
            "history" to {
                compose.openTab("Settings")
                compose.openRow("Watch history")
            },
            "administration" to compose::openAdmin,
            "logs" to {
                compose.openAdmin()
                compose.openRow("Logs")
            },
            "events" to {
                compose.openAdmin()
                compose.openRow("Events")
            },
            "library telemetry" to {
                compose.openAdmin()
                compose.openRow("Library telemetry")
            },
            "a title's metadata" to {
                compose.openTitleMetadata("$ENRICHED (2017)")
            },
        )

    /** Enough in every list that its end is below the fold. */
    private fun fillEveryList() {
        catalog.libraryList = libraries
        val titles = listOf(title) + List(ROWS) { Fixtures.movie(id = "movie-more-$it", title = "Title $it") }
        catalog.pages = listOf(Fixtures.page(items = titles))
        catalog.details[title.id] = Fixtures.movieDetail(title)
        playback.historyPage =
            HistoryPage(
                List(ROWS) { Fixtures.historyEntry(mediaId = "movie-$it").copy(fileId = "file-$it") },
                ROWS.toULong(),
                endCursor = null,
                hasNextPage = false,
            )
        admin.logEntries = List(ROWS) { AdminFixtures.logEntry(id = "log-$it") }
        admin.eventEntries = List(ROWS) { AdminFixtures.event(id = "event-$it") }
        admin.enrichments += AdminFixtures.enrichment(title = ENRICHED)
    }

    /** In steps: a lazy list can stop short of a distance it only estimated. */
    private fun scrollToEnd() {
        repeat(SCROLLS_AT_MOST) {
            val range = compose.frontList().fetchSemanticsNode().config[SemanticsProperties.VerticalScrollAxisRange]
            if (range.value() >= range.maxValue()) return
            compose.frontList().performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, FAR) }
            compose.waitForIdle()
        }
        fail("the list never reached its end")
    }

    /** What is left between the end of the last row and the end of the list, scrolled as far as it goes. */
    private fun roomAfterLastRow(name: String): Int {
        scrollToEnd()
        val list = compose.frontList().fetchSemanticsNode()
        val scrolled = list.config[SemanticsProperties.VerticalScrollAxisRange]
        assertTrue("$name is long enough to scroll", scrolled.value() > 0f)
        // A row scrolled past at speed can be kept, unplaced, where it last was.
        val rows = list.children.filter { it.layoutInfo.isPlaced }
        val lastRowEnd = rows.maxOf { it.positionInWindow.y + it.size.height }
        return (list.positionInWindow.y + list.size.height - lastRowEnd).roundToInt()
    }

    private companion object {
        const val ROWS = 30
        const val ENRICHED = "Needs a match"

        /** Further than any list here is long. */
        const val FAR = 100_000f
        const val SCROLLS_AT_MOST = 20

        val title = Fixtures.movie(description = "A contract killer plans his last job. ".repeat(40))
        val libraries = List(ROWS) { Fixtures.library(id = "library-$it", name = "Library $it") }

        const val PHONE = "w400dp-h800dp-mdpi"
        const val TABLET = "w1280dp-h800dp-land-mdpi"

        /** Still beside a rail, and short enough that every list overflows. */
        const val TABLET_SPLIT = "w1280dp-h500dp-land-mdpi"
    }
}
