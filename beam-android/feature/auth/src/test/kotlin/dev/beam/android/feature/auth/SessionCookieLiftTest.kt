package dev.beam.android.feature.auth

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * Which value the sign-in lifts out of the WebView's cookie jar. The names are
 * passed in, in the order the core lists them, so the parsing is what is under
 * test; which names the server sets is the server's and the core's to test.
 */
class SessionCookieLiftTest {
    @Test
    fun `the prefixed session cookie an HTTPS server sets is lifted`() {
        assertEquals("abc", sessionCookieIn("theme=dark; __Host-beam_session=abc", NAMES))
    }

    @Test
    fun `the plain cookie a plain-HTTP server sets is lifted`() {
        assertEquals("abc", sessionCookieIn("beam_session=abc; theme=dark", NAMES))
    }

    @Test
    fun `the prefixed cookie wins where both are in the jar`() {
        // A sibling host can plant the plain name, never the prefixed one.
        assertEquals(
            "mine",
            sessionCookieIn("beam_session=planted; __Host-beam_session=mine", NAMES),
        )
    }

    @Test
    fun `a cookie whose name merely ends in the session's is not lifted`() {
        assertNull(sessionCookieIn("not_beam_session=abc", NAMES))
    }

    @Test
    fun `an empty value is no session yet`() {
        assertNull(sessionCookieIn("__Host-beam_session=", NAMES))
    }

    private companion object {
        val NAMES = listOf("__Host-beam_session", "beam_session")
    }
}
