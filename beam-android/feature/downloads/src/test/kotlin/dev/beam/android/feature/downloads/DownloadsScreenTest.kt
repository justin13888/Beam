package dev.beam.android.feature.downloads

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.downloadRecord
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.DownloadState

/**
 * Downloads, with a row in each section and so each row action, put through
 * the screen checks.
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
    fun `downloads at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/downloads-font-scale-2.png")
    }

    @Composable
    private fun Downloads() {
        DownloadsScreen(
            state =
                DownloadsUiState(
                    inProgress =
                        listOf(
                            downloadRecord(
                                fileId = "file-1",
                                title = "Arrival",
                                downloadedBytes = 1_200_000_000uL,
                                totalBytes = 4_000_000_000uL,
                                progress = 0.3f,
                            ),
                            downloadRecord(fileId = "file-2", title = "Heat", state = DownloadState.PAUSED),
                        ),
                    failed =
                        listOf(
                            downloadRecord(
                                fileId = "file-3",
                                title = "Thief",
                                state = DownloadState.FAILED,
                                failureMessage = "The server stopped responding.",
                            ),
                        ),
                    completed =
                        listOf(
                            downloadRecord(
                                fileId = "file-4",
                                title = "Le Samourai",
                                state = DownloadState.COMPLETED,
                                downloadedBytes = 4_000_000_000uL,
                                totalBytes = 4_000_000_000uL,
                            ),
                        ),
                ),
            onPlay = {},
            onPause = {},
            onResume = {},
            onRemove = {},
        )
    }
}
