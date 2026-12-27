package dev.beam.android.television

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.ui.allowLocalNetwork
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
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
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "w960dp-h540dp-xhdpi")
@OptIn(ExperimentalTestApi::class)
abstract class TelevisionAppTest {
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

    protected val films =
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

    protected fun onTelevision(steps: (ActivityScenario<MainActivity>) -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            settle()
            steps(scenario)
        }
    }

    protected fun openTab(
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

    protected fun SemanticsNodeInteraction.isOn(): Boolean =
        fetchSemanticsNode().config.getOrNull(SemanticsProperties.Focused) == true

    protected fun tab(label: String): SemanticsNodeInteraction = compose.onNode(hasText(label) and isSelectable())

    /** The one row or button reading [label]. */
    protected fun button(label: String): SemanticsNodeInteraction = compose.onNode(hasText(label) and hasClickAction())

    /** The first tile naming [title]: home lists the same ones in two rows. */
    protected fun tile(title: String): SemanticsNodeInteraction =
        compose.onAllNodes(hasContentDescription(title, substring = true) and hasClickAction()).onFirst()

    protected fun press(key: Key) {
        compose.onRoot().performKeyInput { pressKey(key) }
        settle()
    }

    protected fun back(scenario: ActivityScenario<MainActivity>) {
        scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        settle()
    }

    protected fun settle(): Unit = compose.waitForIdle()
}
