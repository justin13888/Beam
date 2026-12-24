package dev.beam.android.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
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
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection
import javax.inject.Inject

/**
 * Beside a rail, a message at the bottom of a page stays above the system
 * navigation bar (#579).
 *
 * The real activity, sent the insets a device would send, as in
 * [BeamAppListEndsTest]. A message is found by what it says, so where a page
 * hosts it is that page's own business.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "w1280dp-h800dp-land-mdpi")
class BeamAppMessagesTest {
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
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `a title's message is clear of the navigation bar`() {
        val title = Fixtures.movie()
        catalog.pages = listOf(Fixtures.page(items = listOf(title)))
        catalog.details[title.id] = Fixtures.movieDetail(title)
        playback.selection =
            SourceSelection(
                source = Fixtures.source(),
                playability = Playability.Hardware,
                audioTrackIndex = null,
                reason = SelectionReason.Highest,
                rejected = emptyList(),
            )
        assertClearOfNavigationBar("Downloading ${title.title}.") {
            compose.openRow(title.title)
            compose.onNodeWithContentDescription("Download for offline").performClick()
        }
    }

    @Test
    fun `the administration page's message is clear of the navigation bar`() {
        catalog.libraryList = listOf(Fixtures.library(name = "Films"))
        assertClearOfNavigationBar("Scan started.") {
            compose.openAdmin()
            press("Scan Films")
        }
    }

    @Test
    fun `a message about a title's metadata is clear of the navigation bar`() {
        admin.enrichments += AdminFixtures.enrichment(title = "Needs a match")
        assertClearOfNavigationBar("Locks saved.") {
            compose.openTitleMetadata("Needs a match (2017)")
            press("Lock Year")
            compose.frontList().performScrollToNode(hasText("Save"))
            compose.onNodeWithText("Save").performSemanticsAction(SemanticsActions.OnClick)
        }
    }

    /** Presses the control a screen reader calls [name], in the list on screen. */
    private fun press(name: String) {
        compose.frontList().performScrollToNode(hasContentDescription(name))
        compose.onNodeWithContentDescription(name).performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
    }

    /** [show] brings up [message], which then moves up by the navigation bar's height once there is one. */
    private fun assertClearOfNavigationBar(
        message: String,
        show: () -> Unit,
    ) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.waitForIdle()
            show()
            val shown = compose.onNodeWithText(message)
            val before = shown.bounds()

            scenario.dispatch(SYSTEM_BARS)
            compose.waitForIdle()

            assertEquals(before.bottom - NAVIGATION_BAR, shown.bounds().bottom)
        }
    }
}
