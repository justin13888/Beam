package dev.beam.android.feature.downloads

import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.downloadRecord
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import uniffi.beam_client_core.DownloadState

/**
 * Downloads, in every state it has, across the screenshot matrix (#532).
 *
 * Empty and content only: the list is read from the device's own download
 * store as a flow, so there is no request to wait on and none to fail. A
 * download that failed is a row in the content, which the content state shows.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
class DownloadsScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("downloads", case) { state ->
            DownloadsScreen(
                state = downloadsIn(state),
                onPlay = {},
                onPause = {},
                onResume = {},
                onRemove = {},
                onRemoveAll = {},
            )
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> =
            ScreenshotMatrix.cases(setOf(ScreenState.Empty, ScreenState.Content), store = true)
    }
}

/** Downloads in [state]: nothing at all, or a row in each section. */
internal fun downloadsIn(state: ScreenState): DownloadsUiState =
    when (state) {
        ScreenState.Content -> {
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
            )
        }

        ScreenState.Empty -> {
            DownloadsUiState()
        }

        ScreenState.Loading, ScreenState.Error -> {
            error("downloads has no $state state")
        }
    }
