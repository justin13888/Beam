package dev.beam.android.feature.detail

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.RejectedSource
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.RejectionReason
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection

/**
 * A series' detail page, with every action offered and a season of episodes,
 * put through the screen checks; and the source picker over it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class DetailScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `a title's page passes the accessibility checks`() {
        composeRule.setScreen { Detail() }

        composeRule.assertAccessible()
    }

    @Test
    fun `a title's page at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Detail() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/detail-font-scale-2.png")
    }

    @Test
    fun `the source picker passes the accessibility checks`() {
        composeRule.setScreen { Detail(isPickingSource = true) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the source picker says why from resources, not from the core's English`() {
        composeRule.setScreen { Detail(isPickingSource = true) }

        composeRule.onNodeWithText("Highest quality this device can play").assertExists()
        composeRule.onNodeWithText("No VC1 decoder on this device").assertExists()
    }

    // The picker is a bottom sheet, a window of its own, so the reference is of
    // the whole screen rather than of the page's root alone.
    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the source picker at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Detail(isPickingSource = true) }

        composeRule.assertAccessible()
        captureScreenRoboImage("src/test/screenshots/detail-source-picker-font-scale-2.png")
    }

    @Composable
    private fun Detail(isPickingSource: Boolean = false) {
        val uhd = Fixtures.source(fileId = "uhd")
        val hd = Fixtures.source(fileId = "hd", width = 1920u, height = 1080u, videoCodec = "h264")
        val vc1 = Fixtures.source(fileId = "vc1", width = 1920u, height = 1080u, videoCodec = "vc1")
        DetailScreen(
            state =
                LoadState.Success(
                    DetailUiState(
                        detail =
                            Fixtures.showDetail(
                                seasons =
                                    listOf(
                                        Fixtures.season(
                                            number = 1u,
                                            episodes =
                                                listOf(
                                                    Fixtures.episode(played = true),
                                                    Fixtures.episode(id = "episode-2", number = 2u, title = "Return"),
                                                    Fixtures.episode(id = "episode-3", number = 3u, fileId = null),
                                                ),
                                        ),
                                        Fixtures.season(number = 2u),
                                    ),
                            ),
                        selectedSeason = 1u,
                        sources = listOf(uhd, hd, vc1),
                        selection =
                            SourceSelection(
                                source = uhd,
                                playability = Playability.Hardware,
                                audioTrackIndex = null,
                                reason = SelectionReason.Highest,
                                // The row reads the cause from resources; the
                                // core's English detail is never shown.
                                rejected =
                                    listOf(
                                        RejectedSource(
                                            fileId = vc1.fileId,
                                            reason = RejectionReason.VIDEO_CODEC_UNSUPPORTED,
                                            cause = RejectionCause.VideoCodecUnsupported(codec = "VC1"),
                                            detail = "",
                                        ),
                                    ),
                            ),
                        isPickingSource = isPickingSource,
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
}
