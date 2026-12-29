package dev.beam.android.feature.detail

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.lifecycle.SavedStateHandle
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.CollectionRef

/** The pages a title's page leads to -- people's and collections' -- and the way there (issue #723). */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class LinkedPagesTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val catalog = FakeCatalogRepository()
    private val opened = mutableListOf<String>()

    @Before
    fun setUp() = refuseArtwork()

    private fun showPerson(viewModel: PersonViewModel) =
        composeRule.setScreen { PersonRoute(onOpenMedia = opened::add, viewModel = viewModel) }

    private fun person(id: String) = PersonViewModel(catalog, SavedStateHandle(mapOf("personId" to id)))

    private fun collection(id: String) = CollectionViewModel(catalog, SavedStateHandle(mapOf("collectionId" to id)))

    @Test
    fun `a person's page lists their titles by cast and crew, and opens them`() {
        // No portrait and no posters: the page stands without either.
        catalog.personDetails["person-1"] = Fixtures.person()
        showPerson(person("person-1"))

        composeRule.onNodeWithText("Alain Delon").assertIsDisplayed()
        composeRule.assertAccessible()
        composeRule.onNodeWithContentDescription("Le Samouraï, 1967 · Jef Costello").performClick()
        val series = "Le Bureau, Director, Writer"
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasContentDescription(series))
        composeRule.onNodeWithContentDescription(series).performClick()

        assertEquals(listOf("movie-1", "show-1"), opened)
    }

    @Test
    fun `someone hidden from the viewer is said not to be there, with nothing to retry`() {
        showPerson(person("hidden"))

        composeRule
            .onNodeWithText("This person is not credited on anything in a library you can watch.")
            .assertIsDisplayed()
        composeRule.onAllNodesWithText("Try again").assertCountEquals(0)
    }

    @Test
    fun `a collection's films keep the server's order, and open`() {
        catalog.collectionDetails["c"] =
            Fixtures.collection(
                movies =
                    listOf(
                        Fixtures.movie(id = "m-1999", title = "The Matrix"),
                        Fixtures.movie(id = "m-2003", title = "Animatrix"),
                    ),
            )
        composeRule.setScreen { CollectionRoute(onOpenMedia = opened::add, viewModel = collection("c")) }

        composeRule.onNodeWithText("The Samurai Collection").assertIsDisplayed()
        composeRule.assertAccessible()
        val first = composeRule.onNodeWithText("The Matrix", useUnmergedTree = true).fetchSemanticsNode()
        val second = composeRule.onNodeWithText("Animatrix", useUnmergedTree = true).fetchSemanticsNode()
        assertTrue("release order, left to right", first.boundsInRoot.left < second.boundsInRoot.left)
        composeRule.onAllNodesWithContentDescription("Animatrix", substring = true).onFirst().performClick()
        assertEquals(listOf("m-2003"), opened)
    }

    @Test
    fun `a collection hidden from the viewer is said not to be there`() {
        val state = collection("hidden").state.value as LoadState.Failure
        assertTrue(!state.retryable)

        composeRule.setScreen { CollectionRoute(onOpenMedia = {}, viewModel = collection("hidden")) }
        composeRule.onNodeWithText("This collection is not in a library you can watch.").assertIsDisplayed()
    }

    @Test
    fun `a failure can be retried`() {
        catalog.collectionDetails["c"] = Fixtures.collection()
        catalog.failWith = BeamException.Network("offline", retryable = true)
        val viewModel = collection("c")
        assertTrue((viewModel.state.value as LoadState.Failure).retryable)

        catalog.failWith = null
        viewModel.refresh()

        assertEquals(
            "The Samurai Collection",
            viewModel.state.value.valueOrNull
                ?.name,
        )
    }

    @Test
    fun `a film's page leads to its collection and to the people it credits`() {
        val film =
            DetailUiState(
                Fixtures.movieDetail(
                    cast = listOf(Fixtures.credited()),
                    crew = listOf(Fixtures.credited("person-2", "Jean-Pierre Melville", listOf("Director", "Writer"))),
                    collection = CollectionRef("c", "The Samurai Collection"),
                ),
            )
        composeRule.setScreen {
            DetailScreen(
                state = LoadState.Success(film),
                onPlay = {},
                onSelectSeason = {},
                onPickSource = {},
                onDismissPicker = {},
                onDownload = { _, _, _ -> },
                onMessageShown = {},
                onRetry = {},
                onOpenPerson = opened::add,
                onOpenCollection = opened::add,
            )
        }
        val page = composeRule.onAllNodes(hasScrollToNodeAction()).onFirst()

        page.performScrollToNode(hasText("Part of The Samurai Collection"))
        composeRule.onNodeWithText("Part of The Samurai Collection").performClick()
        page.performScrollToNode(hasContentDescription("Alain Delon, Jef Costello"))
        composeRule.onNodeWithContentDescription("Alain Delon, Jef Costello").performClick()
        page.performScrollToNode(hasContentDescription("Jean-Pierre Melville, Director, Writer"))
        composeRule.onNodeWithContentDescription("Jean-Pierre Melville, Director, Writer").performClick()

        assertEquals(listOf("c", "person-1", "person-2"), opened)
    }
}
