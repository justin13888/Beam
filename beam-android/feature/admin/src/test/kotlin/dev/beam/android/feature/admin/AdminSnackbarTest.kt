package dev.beam.android.feature.admin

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
 * A message on the administration page is drawn over the list's rows (#595).
 *
 * Read from the pixels: a message a row covers still exists, and has the same
 * bounds.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-mdpi")
class AdminSnackbarTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `a message is drawn over the library row behind it`() {
        var container = Color.Unspecified
        compose.setScreen {
            container = MaterialTheme.colorScheme.inverseSurface
            AdminScreen(
                state =
                    LoadState.Success(
                        AdminUiState(
                            status = Fixtures.adminStatus(),
                            libraries = List(12) { Fixtures.library(id = "library-$it", name = "Folder $it") },
                            message = uiText(R.string.admin_scan_started),
                        ),
                    ),
                onScan = {},
                onDeleteLibrary = {},
                onSetUserDisabled = { _, _ -> },
                onRetry = {},
            )
        }
        compose.waitForIdle()

        val message = compose.onNodeWithText("Scan started.")
        val bounds = message.fetchSemanticsNode().boundsInRoot
        val rows = compose.onAllNodes(hasText("Folder", substring = true)).fetchSemanticsNodes()
        assertTrue("no row is behind the message", rows.any { it.boundsInRoot.overlaps(bounds) })

        // The first and last lines of pixels hold no glyph, so an uncovered
        // message shows only the snackbar's own colour there.
        val pixels = message.captureToImage().toPixelMap()
        val edges = (0 until pixels.width).flatMap { x -> listOf(pixels[x, 0], pixels[x, pixels.height - 1]) }
        assertEquals(setOf(container), edges.toSet())
    }
}
