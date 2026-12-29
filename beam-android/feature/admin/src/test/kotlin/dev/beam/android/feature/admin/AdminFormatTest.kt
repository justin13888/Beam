package dev.beam.android.feature.admin

import android.content.res.Configuration
import android.icu.text.Bidi
import dev.beam.android.core.model.UiText
import dev.beam.android.core.testing.AdminFixtures
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.ui.resolve
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.PinSource
import uniffi.beam_client_core.ScanJobState
import uniffi.beam_client_core.TitleFile
import java.time.LocalDate
import java.util.Locale

/**
 * The admin screen's pure formatting: ranges, rates and scan lines, read in
 * the default (English) resources the way the screen shows them.
 */
@RunWith(RobolectricTestRunner::class)
class AdminFormatTest {
    private fun UiText.read(): String = resolve(RuntimeEnvironment.getApplication().resources)

    @Test
    fun `a range is the days ending today, today included`() {
        val today = LocalDate.of(2026, 10, 23)
        assertEquals("2026-10-17" to "2026-10-23", TelemetryRange.LAST_7_DAYS.bounds(today))
        assertEquals("2026-10-23", TelemetryRange.LAST_365_DAYS.bounds(today).second)
    }

    @Test
    fun `a failure rate with nothing attempted is zero, not a division by zero`() {
        assertEquals("0%", percent(failureRate(started = 0uL, failed = 0uL)).read())
        assertEquals("25%", percent(failureRate(started = 3uL, failed = 1uL)).read())
    }

    @Test
    fun `a failure count and its rate each stay whole, whichever way the locale reads`() {
        val value = failedValue(started = 22uL, failed = 3uL)

        assertEquals("3 · 12%", value.readIn("en-US"))
        // Right to left: the count comes first, so it is drawn rightmost.
        assertEquals("12% · 3", drawnRightToLeft(value.readIn("he")))
        assertEquals("\u0661\u0662% · \u0663", drawnRightToLeft(value.readIn("ar-EG")))
    }

    @Test
    fun `a scan reads as where it is and what it changed`() {
        assertEquals("Scan queued", scanSummary(Fixtures.scanJob(state = ScanJobState.QUEUED)).read())
        assertEquals(
            "Scanning 30 of 120",
            scanSummary(Fixtures.scanJob(state = ScanJobState.RUNNING, processed = 30uL, total = 120uL)).read(),
        )
        assertEquals(
            "Scanning, 30 so far",
            scanSummary(Fixtures.scanJob(state = ScanJobState.RUNNING, processed = 30uL, total = null)).read(),
        )
        assertEquals(
            "Scanned · 12 added, 3 changed, 1 missing",
            scanSummary(Fixtures.scanJob(state = ScanJobState.SUCCEEDED)).read(),
        )
        assertEquals(
            "Scan failed: the library folder is gone",
            scanSummary(Fixtures.scanJob(state = ScanJobState.FAILED, failure = "the library folder is gone")).read(),
        )
    }

    @Test
    fun `a range is labelled in days, and a year as a year`() {
        assertEquals("7 days", TelemetryRange.LAST_7_DAYS.label.read())
        assertEquals("1 year", TelemetryRange.LAST_365_DAYS.label.read())
    }

    @Test
    fun `a title's detail says why it is unmatched, what pins it and what is locked`() {
        val detail =
            enrichmentDetail(
                AdminFixtures.enrichment(
                    pinnedRef = "tmdb:1",
                    pinSource = PinSource.NFO,
                    lockedFields = listOf(MetadataField.ORIGINAL_TITLE, MetadataField.POSTER),
                    lastError = "no candidate",
                    files = emptyList(),
                ),
            )
        assertEquals("no candidate\nPinned to tmdb:1 by an NFO file\nLocked: Original title, Poster", detail?.read())
        assertNull(enrichmentDetail(AdminFixtures.enrichment(lastError = null, files = emptyList())))
    }

    @Test
    fun `a title's detail names its first files and counts the rest`() {
        val files = (1..6).map { TitleFile("TV", "Dark/E$it.mkv") }

        fun read(
            count: Int,
            total: ULong,
        ) = enrichmentDetail(
            AdminFixtures.enrichment(lastError = null, files = files.take(count), fileCount = total),
        )?.read()

        assertEquals("TV: Dark/E1.mkv\nTV: Dark/E2.mkv", read(2, total = 2uL))
        assertEquals(
            "TV: Dark/E1.mkv\nTV: Dark/E2.mkv\nTV: Dark/E3.mkv\nTV: Dark/E4.mkv\nTV: Dark/E5.mkv\nand 35 more",
            read(6, total = 40uL),
        )
    }

    @Test
    fun `a preview with no collector says nothing is sent`() {
        val off = AdminFixtures.libraryTelemetryPreview(destinationConfigured = false)
        assertEquals(
            "Not sending. Set BEAM_TELEMETRY_URL on the server to opt in; this is what it would send.",
            off.destinationSummary().read(),
        )
        val on = AdminFixtures.libraryTelemetryPreview(destinationConfigured = true)
        assertEquals("Sending to https://collector.example.", on.destinationSummary().read())
    }

    @Test
    fun `a scan's progress bar is determinate only once the files are counted`() {
        assertEquals(0.25f, Fixtures.scanJob(processed = 30uL, total = 120uL).scanFraction())
        assertNull(Fixtures.scanJob(total = null).scanFraction())
        assertNull(
            "an empty library is not 0% of nothing",
            Fixtures.scanJob(processed = 0uL, total = 0uL).scanFraction(),
        )
    }

    private fun UiText.readIn(languageTag: String): String {
        val application = RuntimeEnvironment.getApplication()
        val configuration =
            Configuration(application.resources.configuration).apply { setLocale(Locale.forLanguageTag(languageTag)) }
        return resolve(application.createConfigurationContext(configuration).resources)
    }

    /** [text] as a right-to-left paragraph draws it, read from the left edge. */
    private fun drawnRightToLeft(text: String): String =
        Bidi(text, Bidi.RTL.toInt()).writeReordered(Bidi.REMOVE_BIDI_CONTROLS.toInt() or Bidi.DO_MIRRORING.toInt())
}
