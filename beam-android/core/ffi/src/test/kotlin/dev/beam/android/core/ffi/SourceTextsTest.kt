package dev.beam.android.core.ffi

import dev.beam.android.core.model.UiText
import dev.beam.android.core.testing.Fixtures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.SelectionReason

/**
 * The core's selection outcomes, read from resources. A format argument of the
 * wrong type, or in the wrong position, throws or misreads only when the string
 * is resolved, so each is resolved here against the real resources.
 */
@RunWith(RobolectricTestRunner::class)
class SourceTextsTest {
    @Test
    fun `a downgrade names the height it stepped down to, and says so without one`() {
        assertEquals(
            "Switched to 480p because playback kept stalling",
            SelectionReason.Downgraded(height = 480u).asUiText().read(),
        )
        assertEquals(
            "Switched to a smaller version because playback kept stalling",
            SelectionReason.Downgraded(height = null).asUiText().read(),
        )
    }

    @Test
    fun `every rejection reads with the figures the core gave it`() {
        // Each cause beside the parameters its sentence must show.
        val cases: List<Pair<RejectionCause, List<String>>> =
            listOf(
                RejectionCause.DiscStructureUnsupported to emptyList(),
                RejectionCause.ContainerUnsupported(container = "AVI") to listOf("AVI"),
                RejectionCause.NoVideoStream to emptyList(),
                RejectionCause.VideoCodecUnsupported(codec = "AV1") to listOf("AV1"),
                RejectionCause.ResolutionExceedsDecoder(codec = "HEVC", width = 3840u, height = 2160u) to
                    listOf("HEVC", "3840x2160"),
                RejectionCause.BitrateExceedsDecoder(codec = "H264", megabitsPerSecond = 80uL) to
                    listOf("H264", "80 Mbps"),
                RejectionCause.HdrUnsupported(hdrFormat = "Dolby Vision") to listOf("Dolby Vision"),
                RejectionCause.AudioCodecUnsupported(codecs = listOf("DTS", "TRUEHD")) to listOf("DTS, TRUEHD"),
                RejectionCause.SoftwareDecodeDisabled(codec = "HEVC") to listOf("HEVC"),
                RejectionCause.NoLongerAvailable to emptyList(),
                RejectionCause.NotBestMatch to emptyList(),
                RejectionCause.ExceedsLink(requiredBps = 40_000_000uL) to listOf("40 Mbit/s"),
            )

        for ((cause, figures) in cases) {
            val sentence = cause.asUiText().read()
            assertTrue("$cause reads as a sentence", sentence.isNotBlank())
            for (figure in figures) {
                assertTrue("$cause names $figure: $sentence", sentence.contains(figure))
            }
        }
    }

    @Test
    fun `a version is never said to need less than it does`() {
        val source = Fixtures.source().copy(requiredBps = 10_000_001uL)

        assertEquals("Needs 11 Mbit/s", source.requiredSpeed()!!.read())
        assertNull(source.copy(requiredBps = null).requiredSpeed())
    }

    private fun UiText.read(): String {
        val resources = RuntimeEnvironment.getApplication().resources
        return when (this) {
            is UiText.Resource -> resources.getString(id, *args.toTypedArray())
            else -> error("selection texts are plain string resources, not $this")
        }
    }
}
