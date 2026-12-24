package dev.beam.android.core.ui

import android.content.res.Configuration
import android.content.res.Resources
import android.icu.text.Bidi
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import java.util.Locale
import dev.beam.android.core.ffi.R as CoreR

/**
 * How a text, or a line joined from several, reads on screen. The right-to-left
 * cases compare what is drawn, left to right, because the order the characters
 * are stored in says nothing about the order they are seen in.
 */
@RunWith(RobolectricTestRunner::class)
class UiTextsTest {
    private val english = resourcesIn(Locale.US)
    private val arabic = resourcesIn(Locale.forLanguageTag("ar"))

    @Test
    fun `a date beside a Latin name stays whole in a right-to-left line`() {
        val parts = listOf("Info", "library_scan", ARABIC_DATE)
        val expected = "12:30:00 ,2026/01/01 · library_scan · Info"

        assertEquals(expected, drawn(parts.joinMetadata(arabic)))
        assertEquals(expected, drawn(joined(parts).resolve(arabic)))
    }

    @Test
    fun `a Latin part keeps its punctuation in a right-to-left line`() {
        assertEquals(
            "$DRAWN_ARABIC_WORD · https://beam.example/",
            drawn(listOf("https://beam.example/", ARABIC_WORD).joinMetadata(arabic)),
        )
    }

    @Test
    fun `numbers in Arabic digits stay whole in a right-to-left line`() {
        val parts = listOf("\u0663", "\u0661\u0662%")
        val expected = "\u0661\u0662% · \u0663"

        assertEquals(expected, drawn(parts.joinMetadata(arabic)))
        assertEquals(expected, drawn(joined(parts).resolve(arabic)))
    }

    @Test
    fun `an empty part leaves no separator behind`() {
        val parts = listOf("", "HEVC", "", "MKV", "")

        assertEquals("HEVC · MKV", parts.joinMetadata(english))
        assertEquals("MKV · HEVC", drawn(parts.joinMetadata(arabic)))
        assertEquals("", listOf("", "").joinMetadata(arabic))
    }

    @Test
    fun `a left-to-right line gains no invisible characters`() {
        val parts = listOf("1080p", "4.2 GB", "1/1/2026, 12:30:00 PM")

        assertEquals("1080p · 4.2 GB · 1/1/2026, 12:30:00 PM", parts.joinMetadata(english))
    }

    @Test
    fun `a value shown on its own keeps its order in a right-to-left locale`() {
        for (text in listOf("4.0 GB", "The server stopped responding.")) {
            assertEquals(text, drawn(text.verbatim().resolve(arabic)))
        }
        assertEquals("", "".verbatim().resolve(arabic))
    }

    @Test
    fun `an English sentence reads in its own order in a right-to-left locale`() {
        val cases =
            listOf(
                uiText(CoreR.string.rejection_container, "MKV") to "This device cannot open MKV files",
                uiText(CoreR.string.rejection_container, "MKV".verbatim()) to "This device cannot open MKV files",
                uiText(CoreR.string.rejection_hdr, "HDR10") to "This device cannot decode HDR10",
                uiText(CoreR.string.error_client_certificate_refused, "beam.example") to
                    "beam.example refused the client certificate chosen for it.",
                uiText(CoreR.string.error_unauthenticated) to "Sign in to continue.",
                UiText.Plural(CoreR.plurals.error_rate_limited, 5) to
                    "The server is busy. Try again in ${arabicDigits(5)} seconds.",
            )
        for ((text, expected) in cases) assertEquals(expected, drawn(text.resolve(arabic)))
    }

    @Test
    fun `a right-to-left argument stays whole inside an English sentence`() {
        val title = "$ARABIC_WORD 2 $ARABIC_WORD"
        val drawnTitle = "$DRAWN_ARABIC_WORD 2 $DRAWN_ARABIC_WORD"
        val cases =
            listOf(
                uiText(R.string.continue_watching_resume, title, "4.0 GB") to "Resume $drawnTitle, 4.0 GB",
                // Side by side, two of them would otherwise swap places.
                uiText(R.string.continue_watching_resume, title, ARABIC_WORD) to
                    "Resume $drawnTitle, $DRAWN_ARABIC_WORD",
                uiText(CoreR.string.error_client_certificate_refused, title) to
                    "$drawnTitle refused the client certificate chosen for it.",
                uiText(CoreR.string.rejection_hdr, title) to "This device cannot decode $drawnTitle",
            )
        for ((text, expected) in cases) assertEquals(expected, drawn(text.resolve(arabic)))
    }

    @Test
    fun `a right-to-left template keeps its left-to-right arguments whole`() {
        val cases =
            listOf(
                "$ARABIC_WORD %1\$s, %2\$s." to ".4.0 GB ,The end. $DRAWN_ARABIC_WORD",
                // Neither an opening argument nor a Latin name decides the direction.
                "%1\$s $ARABIC_WORD %2\$s." to ".4.0 GB $DRAWN_ARABIC_WORD The end.",
                "Beam $ARABIC_WORD %1\$s." to ".The end. $DRAWN_ARABIC_WORD Beam",
            )
        for ((template, expected) in cases) {
            assertEquals(expected, drawn(uiText(0, "The end.", "4.0 GB").resolve(arabicWith(template))))
        }
    }

    @Test
    fun `a template with no words reads as its first text does`() {
        val resources = arabicWith("%1\$s (%2\$d)")

        assertEquals("Heat (${arabicDigits(1995)})", drawn(uiText(0, "Heat", 1995).resolve(resources)))
        assertEquals(
            "(${arabicDigits(1995)}) $DRAWN_ARABIC_WORD",
            drawn(uiText(0, ARABIC_WORD, 1995).resolve(resources)),
        )
    }

    @Test
    fun `sentences joined into one text read on in order`() {
        val sentences = listOf("Not saved.".verbatim(), uiText(CoreR.string.error_unauthenticated))

        assertEquals("Not saved. Sign in to continue.", drawn(UiText.Joined(sentences).resolve(arabic)))
        assertEquals(
            "Not saved.\nSign in to continue.",
            drawn(UiText.Joined(sentences, separator = "\n").resolve(arabic)),
        )
    }

    @Test
    fun `a resolved sentence is one part of a metadata line`() {
        val sentence = uiText(CoreR.string.rejection_container, "MKV")
        val expected = "4.0 GB · This device cannot open MKV files"

        assertEquals(expected, drawn(listOf(sentence.resolve(arabic), "4.0 GB").joinMetadata(arabic)))
        assertEquals(
            expected,
            drawn(UiText.Joined(listOf(sentence, "4.0 GB".verbatim()), separator = " · ").resolve(arabic)),
        )
    }

    @Test
    fun `a value or an argument gains nothing in a left-to-right locale`() {
        for (text in listOf("4.0 GB", "The end.", ARABIC_WORD)) {
            assertEquals(text, text.verbatim().resolve(english))
            assertEquals(
                "Resume $text, $text",
                uiText(R.string.continue_watching_resume, text, text.verbatim()).resolve(english),
            )
        }
    }

    @Test
    fun `text already in its own direction is not wrapped again`() {
        val texts = listOf("4.0 GB".verbatim(), uiText(CoreR.string.rejection_container, "MKV"))
        for (once in texts.map { it.resolve(arabic) }) {
            assertEquals(once, once.verbatim().resolve(arabic))
            assertEquals(once, listOf(once).joinMetadata(arabic))
        }
    }

    private fun joined(parts: List<String>): UiText = UiText.Joined(parts.map { it.verbatim() }, separator = " · ")

    private fun resourcesIn(locale: Locale): Resources {
        val application = RuntimeEnvironment.getApplication()
        val configuration = Configuration(application.resources.configuration).apply { setLocale(locale) }
        return application.createConfigurationContext(configuration).resources
    }

    /** [number] in the digits an Arabic locale formats it with. */
    private fun arabicDigits(number: Int): String = String.format(arabic.configuration.locales[0], "%d", number)

    /** Arabic resources whose every string is [template], as a translation would have it. */
    @Suppress("DEPRECATION") // The only constructor there is, and only its text is replaced.
    private fun arabicWith(template: String): Resources =
        object : Resources(arabic.assets, arabic.displayMetrics, arabic.configuration) {
            override fun getText(id: Int): CharSequence = template
        }

    /** [text] as right-to-left paragraphs draw it, each line read from the left edge. */
    private fun drawn(text: String): String =
        text.lines().joinToString("\n") { line ->
            // Mirrored, as a bracket in right-to-left text is on screen.
            Bidi(line, Bidi.RTL.toInt()).writeReordered(Bidi.REMOVE_BIDI_CONTROLS.toInt() or Bidi.DO_MIRRORING.toInt())
        }

    private companion object {
        const val ARABIC_WORD = "\u063A\u064A\u0631"

        /** [ARABIC_WORD] from the left edge: its last letter first. */
        const val DRAWN_ARABIC_WORD = "\u0631\u064A\u063A"

        /** A date as Arabic writes it: a right-to-left mark before each slash. */
        const val ARABIC_DATE = "01\u200F/01\u200F/2026, 12:30:00"
    }
}
