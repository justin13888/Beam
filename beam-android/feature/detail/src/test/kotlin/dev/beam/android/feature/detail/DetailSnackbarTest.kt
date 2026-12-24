package dev.beam.android.feature.detail

import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.uiText
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * A message on a series' page is drawn over the episodes' rows (#595).
 *
 * Read from the pixels: a message a row covers still exists, and has the same
 * bounds.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-mdpi")
class DetailSnackbarTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `a message is drawn over the episode row behind it`() {
        val episodes =
            List(12) { Fixtures.episode(id = "episode-$it", number = it.toUInt() + 1u, title = "Chapter $it") }
        var container = Color.Unspecified
        compose.setScreen {
            container = MaterialTheme.colorScheme.inverseSurface
            DetailScreen(
                state =
                    LoadState.Success(
                        DetailUiState(
                            detail = Fixtures.showDetail(seasons = listOf(Fixtures.season(episodes = episodes))),
                            selectedSeason = 1u,
                            message = uiText(R.string.detail_download_started, "Pilot"),
                        ),
                    ),
                onPlay = {},
                onSelectSeason = {},
                onPickSource = {},
                onDismissPicker = {},
                onDownload = { _, _, _ -> },
                onMessageShown = {},
                onRetry = {},
            )
        }
        compose.waitForIdle()

        val message = compose.onNodeWithText("Downloading Pilot.")
        val bounds = message.fetchSemanticsNode().boundsInRoot
        val rows = compose.onAllNodes(hasText("Chapter", substring = true)).fetchSemanticsNodes()
        assertTrue("no row is behind the message", rows.any { it.boundsInRoot.overlaps(bounds) })

        // The first and last lines of pixels hold no glyph, so an uncovered
        // message shows only the snackbar's own colour there.
        val pixels = message.captureToImage().toPixelMap()
        val edges = (0 until pixels.width).flatMap { x -> listOf(pixels[x, 0], pixels[x, pixels.height - 1]) }
        assertEquals(setOf(container), edges.toSet())
    }
}
