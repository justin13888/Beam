package dev.beam.android.core.testing

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import dev.beam.android.core.designsystem.component.Artwork
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.util.concurrent.CountDownLatch

/**
 * The screen checks fail on the defects they exist to catch.
 *
 * Each case is a pair: the defect fails, and the same control without it
 * passes. The passing half is what shows the failure is the defect's and not
 * the harness refusing everything.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-mdpi")
class ScreenChecksTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `an icon button with no label fails the accessibility checks`() {
        composeRule.setScreen {
            IconButton(onClick = {}) { Icon(Icons.Rounded.Close, contentDescription = null) }
        }

        assertThrows(Throwable::class.java) { composeRule.assertAccessible() }
    }

    @Test
    fun `the same icon button with a label passes`() {
        composeRule.setScreen {
            IconButton(onClick = {}) { Icon(Icons.Rounded.Close, contentDescription = "Close") }
        }

        composeRule.assertAccessible()
    }

    @Test
    fun `a control smaller than 48dp fails the accessibility checks`() {
        composeRule.setScreen {
            IconButton(onClick = {}, modifier = Modifier.width(24.dp).height(24.dp)) {
                Icon(Icons.Rounded.Close, contentDescription = "Close")
            }
        }

        assertThrows(Throwable::class.java) { composeRule.assertAccessible() }
    }

    @Test
    fun `text cut off by a fixed height fails at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) {
            Box(modifier = Modifier.height(12.dp)) { Text("Continue watching") }
        }

        assertThrows(AssertionError::class.java) { composeRule.assertNoClippedText() }
    }

    @Test
    fun `text cut short at its line limit without an ellipsis fails`() {
        composeRule.setScreen(fontScale = LargestFontScale) {
            Box(modifier = Modifier.width(48.dp)) {
                Text("Continue watching", maxLines = 2, overflow = TextOverflow.Clip)
            }
        }

        assertThrows(AssertionError::class.java) { composeRule.assertNoClippedText() }
    }

    @Test
    fun `the same text ending in an ellipsis is not clipped`() {
        composeRule.setScreen(fontScale = LargestFontScale) {
            Box(modifier = Modifier.width(48.dp)) {
                Text("Continue watching", maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }

        composeRule.assertNoClippedText()
    }

    @Test
    fun `a dialog is drawn at the screen's font scale, not the host's`() {
        var dialogFontScale = 0f
        composeRule.setScreen(fontScale = LargestFontScale) {
            Dialog(onDismissRequest = {}) { dialogFontScale = LocalDensity.current.fontScale }
        }
        composeRule.waitForIdle()

        // A dialog is a window of its own, with a density of its own: unless
        // the font scale reaches it, every dialog and sheet is checked at 1.
        assertEquals(LargestFontScale, dialogFontScale)
    }

    /**
     * Artwork shows a shimmer until its request fails and an icon after. Were
     * the failure decided on a background thread, a busy host could draw the
     * screen before it, and the same screenshot would differ between runs. So
     * every background thread is kept busy here.
     */
    @Test
    fun `artwork has settled by the time a screen is checked, however busy the host`() {
        val release = CountDownLatch(1)
        val busy = CoroutineScope(Dispatchers.IO)
        repeat(BACKGROUND_THREADS) { busy.launch { release.await() } }
        try {
            composeRule.setScreen {
                Artwork(url = "https://beam.local/poster", contentDescription = "Poster")
            }
            composeRule.waitForIdle()

            composeRule.onNodeWithContentDescription("Poster").assertDoesNotExist()
        } finally {
            release.countDown()
            runBlocking { busy.coroutineContext.job.cancelAndJoin() }
        }
    }

    @Test
    fun `faded text on an enabled control fails the accessibility checks`() {
        composeRule.setScreen {
            TextButton(onClick = {}) {
                Text("Add library", color = MaterialTheme.colorScheme.onSurface.copy(alpha = FADED))
            }
        }

        assertThrows(Throwable::class.java) { composeRule.assertAccessible() }
    }

    @Test
    fun `the same faded text on a disabled control passes`() {
        composeRule.setScreen {
            TextButton(onClick = {}, enabled = false) {
                Text("Add library", color = MaterialTheme.colorScheme.onSurface.copy(alpha = FADED))
            }
        }

        composeRule.assertAccessible()
    }

    private companion object {
        /** Material's disabled-content alpha. */
        const val FADED = 0.38f

        /** More than the IO dispatcher runs at once, so nothing else on it starts. */
        const val BACKGROUND_THREADS = 256
    }
}
