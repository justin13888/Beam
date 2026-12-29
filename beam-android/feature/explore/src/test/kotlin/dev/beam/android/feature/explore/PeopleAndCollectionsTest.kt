package dev.beam.android.feature.explore

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.core.testing.setScreen
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.CollectionSummary
import uniffi.beam_client_core.PersonSummary

/** People search and paging, over a catalog that answers by name (issue #723). */
@OptIn(ExperimentalCoroutinesApi::class)
class PeopleViewModelTest {
    @Before
    fun setUp() = Dispatchers.setMain(StandardTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    private val catalog =
        FakeCatalogRepository().apply {
            for ((id, name) in listOf("a" to "Alain Delon", "f" to "François Périer", "n" to "Nathalie Delon")) {
                personDetails[id] = Fixtures.person(id = id, name = name)
            }
        }

    private fun TestScope.opened() = PeopleViewModel(catalog).also { testScheduler.advanceUntilIdle() }

    private val PeopleViewModel.names get() =
        list.value.items
            .map { it.name }

    @Test
    fun `everyone is listed until a name is typed, which is searched for once`() =
        runTest {
            val viewModel = opened()
            assertEquals(3, viewModel.names.size)

            viewModel.onQueryChange("del")
            viewModel.onQueryChange(" delon ")
            testScheduler.advanceUntilIdle()

            assertEquals(listOf("Alain Delon", "Nathalie Delon"), viewModel.names)
            assertEquals(listOf(null to null, "delon" to null), catalog.peopleCalls)
        }

    @Test
    fun `a further page follows the last, within the search`() =
        runTest {
            catalog.peoplePageSize = 1
            val viewModel = opened()
            viewModel.onQueryChange("delon")
            testScheduler.advanceUntilIdle()
            assertTrue(viewModel.list.value.hasMore)

            // Another search is being typed, but the rows are still this one's.
            viewModel.onQueryChange("d")
            viewModel.loadMore()
            testScheduler.runCurrent()
            viewModel.onQueryChange("delon")

            assertEquals(listOf("Alain Delon", "Nathalie Delon"), viewModel.names)
            assertEquals("delon" to "a", catalog.peopleCalls.last())
            assertFalse(viewModel.list.value.hasMore)
            viewModel.loadMore()
            testScheduler.runCurrent()
            assertEquals("nothing follows the last page", 3, catalog.peopleCalls.size)
        }

    @Test
    fun `a failed page keeps the rows there are, and a failed search has none`() =
        runTest {
            catalog.peoplePageSize = 1
            val viewModel = opened()
            catalog.failWith = BeamException.Network("offline", retryable = true)

            viewModel.loadMore()
            testScheduler.advanceUntilIdle()
            assertEquals(listOf("Alain Delon"), viewModel.names)
            assertNotNull(viewModel.list.value.error)

            viewModel.onQueryChange("nathalie")
            testScheduler.advanceUntilIdle()
            assertTrue(viewModel.names.isEmpty())

            catalog.failWith = null
            viewModel.reload()
            testScheduler.advanceUntilIdle()
            assertEquals(listOf("Nathalie Delon"), viewModel.names)
            assertNull(viewModel.list.value.error)
        }

    @Test
    fun `the collections are listed with how many films each holds`() =
        runTest {
            catalog.collectionDetails["c"] = Fixtures.collection(id = "c")
            val viewModel = CollectionsViewModel(catalog)
            testScheduler.advanceUntilIdle()

            val listed =
                viewModel.list.value.items
                    .map { it.id to it.movieCount }
            assertEquals(listOf("c" to 2u), listed)
        }
}

/** The two lists as they are drawn: what a tile reads and leads to, and why a list is empty. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class PeopleAndCollectionsScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Before
    fun setUp() = refuseArtwork()

    @Test
    fun `a collection is opened by its tile, with a picture or without one`() {
        val opened = mutableListOf<String>()
        composeRule.setScreen {
            CollectionsScreen(
                state =
                    PagedListState(
                        listOf(
                            CollectionSummary("bare", "Bare", null, 1u),
                            CollectionSummary("matrix", "The Matrix Collection", "https://beam.test/poster", 4u),
                        ),
                    ),
                onOpenCollection = opened::add,
                onLoadMore = {},
                onRetry = {},
            )
        }

        composeRule.assertAccessible()
        composeRule.onNodeWithContentDescription("Bare, 1 film").performClick()
        composeRule.onNodeWithContentDescription("The Matrix Collection, 4 films").performClick()
        assertEquals(listOf("bare", "matrix"), opened)
    }

    @Test
    fun `a person is opened by their tile`() {
        val opened = mutableListOf<String>()
        composeRule.setScreen {
            People(state = PagedListState(listOf(PersonSummary("a", "Alain Delon", null))), onOpenPerson = opened::add)
        }

        composeRule.assertAccessible()
        composeRule.onNodeWithContentDescription("Alain Delon").performClick()
        assertEquals(listOf("a"), opened)
    }

    @Test
    fun `a search that finds no one says so, rather than that there is no one`() {
        composeRule.setScreen { People(query = "nobody", state = PagedListState()) }

        composeRule.onNodeWithText("No one by that name is in your libraries.").assertIsDisplayed()
    }

    @Composable
    private fun People(
        state: PagedListState<PersonSummary>,
        query: String = "",
        onOpenPerson: (String) -> Unit = {},
    ) {
        PeopleScreen(
            query = query,
            state = state,
            onQueryChange = {},
            onOpenPerson = onOpenPerson,
            onLoadMore = {},
            onRetry = {},
        )
    }
}
