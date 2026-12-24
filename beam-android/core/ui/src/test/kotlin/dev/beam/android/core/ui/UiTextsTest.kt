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
        val notSignedIn = "\u063A\u064A\u0631"

        assertEquals(
            "${notSignedIn.reversed()} · https://beam.example/",
            drawn(listOf("https://beam.example/", notSignedIn).joinMetadata(arabic)),
        )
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
    fun `a text argument keeps its order in a right-to-left message`() {
        val asString = uiText(R.string.continue_watching_resume, "The end.", "4.0 GB")
        val asText = uiText(R.string.continue_watching_resume, "The end.".verbatim(), "4.0 GB".verbatim())

        assertEquals("4.0 GB ,The end. Resume", drawn(asString.resolve(arabic)))
        assertEquals(asString.resolve(arabic), asText.resolve(arabic))
    }

    @Test
    fun `a value or an argument gains nothing in a left-to-right locale`() {
        val arabicTitle = "\u063A\u064A\u0631"

        for (text in listOf("4.0 GB", "The end.", arabicTitle)) {
            assertEquals(text, text.verbatim().resolve(english))
            assertEquals(
                "Resume $text, $text",
                uiText(R.string.continue_watching_resume, text, text.verbatim()).resolve(english),
            )
        }
    }

    @Test
    fun `text already in its own direction is not wrapped again`() {
        val once = "4.0 GB".verbatim().resolve(arabic)

        assertEquals(once, once.verbatim().resolve(arabic))
        assertEquals(once, listOf(once).joinMetadata(arabic))
    }

    private fun joined(parts: List<String>): UiText = UiText.Joined(parts.map { it.verbatim() }, separator = " · ")

    private fun resourcesIn(locale: Locale): Resources {
        val application = RuntimeEnvironment.getApplication()
        val configuration = Configuration(application.resources.configuration).apply { setLocale(locale) }
        return application.createConfigurationContext(configuration).resources
    }

    /** [line] as a right-to-left paragraph draws it, read from the left edge. */
    private fun drawn(line: String): String =
        Bidi(line, Bidi.RTL.toInt()).writeReordered(Bidi.REMOVE_BIDI_CONTROLS.toInt())

    private companion object {
        /** A date as Arabic writes it: a right-to-left mark before each slash. */
        const val ARABIC_DATE = "01\u200F/01\u200F/2026, 12:30:00"
    }
}
