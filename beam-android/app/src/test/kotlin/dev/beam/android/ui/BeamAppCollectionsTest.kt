package dev.beam.android.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.refuseArtwork
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import javax.inject.Inject

/**
 * Explore leads to collections and to people, and those pages and a title's
 * lead to one another (issue #723): each opens the one chosen, by the id its
 * back-stack entry carries into the page's view model.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class BeamAppCollectionsTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var catalog: FakeCatalogRepository

    @Inject
    lateinit var playback: FakePlaybackRepository

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        // No fetchers, so every poster fails locally rather than reaching for
        // a server that does not exist.
        refuseArtwork()
        playback.continueWatchingRows = emptyList()
        catalog.collectionDetails["other"] = Fixtures.collection(id = "other", name = "Another Collection")
        catalog.collectionDetails["samurai"] = Fixtures.collection(id = "samurai", movies = listOf(FILM))
        catalog.personDetails["delon"] = Fixtures.person(id = "delon")
        catalog.details[FILM.id] = Fixtures.movieDetail(FILM, cast = listOf(Fixtures.credited(id = "delon")))
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `explore leads to a collection, its film, and someone in its cast`() {
        ActivityScenario.launch(MainActivity::class.java).use {
            compose.onAllNodesWithText("Explore").onFirst().performClick()
            compose.onNodeWithText("Collections").performClick()
            compose.onNodeWithContentDescription("The Samurai Collection, 1 film").performClick()
            compose.onNodeWithContentDescription(FILM.title, substring = true).performClick()

            val actor = hasContentDescription("Alain Delon, Jef Costello")
            compose.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(actor)
            compose.onNode(actor).performClick()

            compose.onNodeWithContentDescription("Le Samouraï, 1967 · Jef Costello").assertIsDisplayed()
        }
    }

    @Test
    fun `explore leads to people, and to one of them`() {
        ActivityScenario.launch(MainActivity::class.java).use {
            compose.onAllNodesWithText("Explore").onFirst().performClick()
            compose.onNodeWithText("People").performClick()
            compose.onNodeWithContentDescription("Alain Delon").performClick()

            compose.onNodeWithContentDescription("Le Samouraï, 1967 · Jef Costello").assertIsDisplayed()
        }
    }

    private companion object {
        val FILM = Fixtures.movie(id = "film", title = "Le Cercle rouge")
    }
}
