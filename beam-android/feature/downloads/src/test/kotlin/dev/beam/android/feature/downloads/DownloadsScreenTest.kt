package dev.beam.android.feature.downloads

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import dev.beam.android.core.ffi.demo.DemoMode
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.downloadRecord
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.DownloadState

/**
 * Downloads, with a row in each section and so each row action, put through
 * the screen checks. Its references are [DownloadsScreenshotTest]'s.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class DownloadsScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `downloads pass the accessibility checks`() {
        composeRule.setScreen { Downloads() }

        composeRule.assertAccessible()
    }

    @Test
    fun `downloads pass the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads() }

        composeRule.assertAccessible()
    }

    @Test
    fun `an empty list passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads(ScreenState.Empty) }

        composeRule.assertAccessible()
    }

    @Test
    @Config(qualifiers = "w640dp-h240dp-land-xhdpi")
    fun `an empty list in a short window at the largest font scale scrolls to deleting every download`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads(ScreenState.Empty) }

        // Out of sight at first, or this window would not be short enough to
        // prove anything.
        composeRule.onNodeWithText(DELETE_ALL).assertIsNotDisplayed()
        composeRule.onNodeWithText(DELETE_ALL).performScrollTo().performClick()

        composeRule.onNodeWithText(CONFIRM_TITLE).assertIsDisplayed()
    }

    @Test
    fun `the delete-all confirmation passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads(ScreenState.Empty) }

        composeRule.onNodeWithText(DELETE_ALL).performClick()

        composeRule.onNodeWithText(CONFIRM_TITLE).assertIsDisplayed()
        composeRule.assertAccessible()
    }

    @Test
    fun `an empty list still deletes every download once confirmed`() {
        // What the list cannot show may still hold files (#575).
        val repository = FakeDownloadRepository()
        showRoute(repository)

        composeRule.onNodeWithText(DELETE_ALL).performClick()
        composeRule.waitForIdle()
        assertFalse("deleted before the viewer confirmed", repository.removedEverything)
        composeRule.onNodeWithText("Delete").performClick()
        composeRule.waitForIdle()

        assertTrue(repository.removedEverything)
        composeRule.onNodeWithText(CONFIRM_TITLE).assertDoesNotExist()
    }

    @Test
    fun `cancelling the confirmation deletes nothing`() {
        val repository = FakeDownloadRepository()
        showRoute(repository)

        composeRule.onNodeWithText(DELETE_ALL).performClick()
        composeRule.onNodeWithText("Cancel").performClick()
        composeRule.waitForIdle()

        assertFalse(repository.removedEverything)
        composeRule.onNodeWithText(CONFIRM_TITLE).assertDoesNotExist()
    }

    @Test
    fun `a list with downloads offers deleting all of them at its end`() {
        val repository =
            FakeDownloadRepository(
                List(20) { downloadRecord(fileId = "file-$it", title = "Film $it", state = DownloadState.COMPLETED) },
            )
        showRoute(repository)

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(DELETE_ALL))
        composeRule.onNodeWithText(DELETE_ALL).performClick()
        composeRule.onNodeWithText("Delete").performClick()

        composeRule.onNodeWithText("No downloads").assertIsDisplayed()
        assertTrue(repository.removedEverything)
    }

    private fun showRoute(repository: FakeDownloadRepository) {
        val viewModel = DownloadsViewModel(repository, FakeCatalogRepository(), FakePlaybackRepository(), DemoMode())
        composeRule.setScreen { DownloadsRoute(onPlay = {}, viewModel = viewModel) }
    }

    @Test
    fun `the demo explains that downloads are off, and offers nothing to delete`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads(DownloadsUiState(isDemo = true)) }

        composeRule.onNodeWithText("Downloads are off in the demo").assertIsDisplayed()
        composeRule.onNodeWithText(DELETE_ALL).assertDoesNotExist()
        composeRule.assertAccessible()
    }

    @Composable
    private fun Downloads(state: ScreenState = ScreenState.Content) = Downloads(downloadsIn(state))

    @Composable
    private fun Downloads(state: DownloadsUiState) {
        DownloadsScreen(
            state = state,
            onPlay = {},
            onPause = {},
            onResume = {},
            onRemove = {},
            onRemoveAll = {},
        )
    }

    private companion object {
        const val DELETE_ALL = "Delete all downloads"
        const val CONFIRM_TITLE = "Delete all downloads?"
    }
}
