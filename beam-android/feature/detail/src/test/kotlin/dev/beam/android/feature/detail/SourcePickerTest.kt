package dev.beam.android.feature.detail

import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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
 * Which rows of the source picker a viewer can pick (#549).
 *
 * The core reports every playable file it did not choose as a rejection with
 * [RejectionCause.NotBestMatch], so "has a rejection" is not "cannot play".
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class SourcePickerTest {
    @get:Rule
    val composeRule = createComposeRule()

    private var uhd = Fixtures.source(fileId = "uhd")
    private val hd = Fixtures.source(fileId = "hd", width = 1920u, height = 1080u, videoCodec = "h264")
    private val vc1 = Fixtures.source(fileId = "vc1", width = 1920u, height = 1080u, videoCodec = "vc1")
    private val gone = Fixtures.source(fileId = "gone", width = 1280u, height = 720u, videoCodec = "h264")

    private val played = mutableListOf<PlaybackRequest>()
    private var measured = 0

    @Test
    fun `a version the policy did not pick can be picked, and plays pinned`() {
        show()

        composeRule
            .onNodeWithText("Available, but not the best match for this device")
            .assertHasClickAction()
            .performClick()

        assertEquals(listOf("hd"), played.map { it.fileId })
        // Pinned is how the client asks for that one file and no other: the
        // player never swaps it for the policy's choice.
        assertTrue("a picked version must be pinned", played.single().isSourcePicked)
    }

    @Test
    fun `a version the link is too slow for can be picked, and plays pinned`() {
        show(hdCause = RejectionCause.ExceedsLink(requiredBps = 30_000_000uL))

        composeRule.onNodeWithText("30 Mbit/s", substring = true).assertHasClickAction().performClick()

        assertEquals(listOf("hd"), played.map { it.fileId })
        assertTrue("a picked version must be pinned", played.single().isSourcePicked)
    }

    @Test
    fun `the picker says what each version needs, and what there is`() {
        uhd = uhd.copy(requiredBps = 9_100_000uL)
        show(linkBps = 24_300_000uL)

        composeRule.onNodeWithText("Your connection: 24 Mbit/s").assertIsDisplayed()
        composeRule.onNodeWithText("Needs 10 Mbit/s", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("Measure connection speed").assertDoesNotExist()
    }

    @Test
    fun `measuring a metered connection is offered with its cost, and starts on a press`() {
        show(offersMeasuring = true)
        composeRule.onNodeWithText("Uses up to 4 MB of data").assertIsDisplayed()
        assertEquals(0, measured)

        composeRule.onNodeWithText("Measure connection speed").performClick()

        assertEquals(1, measured)
    }

    @Test
    fun `a version this device cannot play stays unpickable`() {
        show()

        composeRule
            .onNodeWithText("No VC1 decoder on this device")
            .assertHasNoClickAction()
            .performClick()

        assertEquals(emptyList<PlaybackRequest>(), played)
    }

    @Test
    fun `a version that is no longer available stays unpickable, though excluded by policy`() {
        // Same coarse reason as NotBestMatch, so keying on the reason alone
        // would offer a file that is gone.
        show()

        composeRule
            .onNodeWithText("That version is no longer available")
            .assertHasNoClickAction()
            .performClick()

        assertEquals(emptyList<PlaybackRequest>(), played)
    }

    private fun show(
        hdCause: RejectionCause = RejectionCause.NotBestMatch,
        linkBps: ULong? = null,
        offersMeasuring: Boolean = false,
    ) {
        composeRule.setScreen {
            DetailScreen(
                state =
                    LoadState.Success(
                        DetailUiState(
                            detail = Fixtures.movieDetail(),
                            sources = listOf(uhd, hd, vc1, gone),
                            selection =
                                SourceSelection(
                                    source = uhd,
                                    playability = Playability.Hardware,
                                    audioTrackIndex = null,
                                    reason = SelectionReason.Highest,
                                    rejected =
                                        listOf(
                                            RejectedSource(
                                                fileId = hd.fileId,
                                                reason = RejectionReason.EXCLUDED_BY_POLICY,
                                                cause = hdCause,
                                                detail = "",
                                            ),
                                            RejectedSource(
                                                fileId = vc1.fileId,
                                                reason = RejectionReason.VIDEO_CODEC_UNSUPPORTED,
                                                cause = RejectionCause.VideoCodecUnsupported(codec = "VC1"),
                                                detail = "",
                                            ),
                                            RejectedSource(
                                                fileId = gone.fileId,
                                                reason = RejectionReason.EXCLUDED_BY_POLICY,
                                                cause = RejectionCause.NoLongerAvailable,
                                                detail = "",
                                            ),
                                        ),
                                    linkBps = linkBps,
                                ),
                            isPickingSource = true,
                            offersMeasuring = offersMeasuring,
                        ),
                    ),
                onPlay = { played += it },
                onSelectSeason = {},
                onPickSource = {},
                onDismissPicker = {},
                onDownload = { _, _, _ -> },
                onMessageShown = {},
                onRetry = {},
                onMeasureLink = { measured++ },
            )
        }
    }
}
