package dev.beam.android.core.testing

import uniffi.beam_client_core.BeamException

/** The one sign-in a [FakeServerRepository] has the system browser out on, as the core keeps it. */
public class BrowserLogin internal constructor() {
    internal var isSupported: Boolean = false

    /** The server being signed in to, until it is or another sign-in begins. */
    internal var awaited: String? = null
        private set

    internal fun start(serverId: String): String? {
        if (!isSupported) return null
        awaited = serverId
        return URL
    }

    /** Uses the sign-in up on the right [link]; a wrong one leaves it, as the core does. */
    internal fun accept(link: String) {
        if (link != LINK) {
            throw BeamException.BadRequest(
                "Unknown, already-used, or expired sign-in",
                "https://beam.justinchung.net/reference/errors/#app-login-invalid",
            )
        }
        awaited = null
    }

    public companion object {
        /** What the system browser is opened with. */
        public const val URL: String = "https://beam.example.com/v1/auth/login?app_challenge=c"

        /** What it opens the app with once the viewer has signed in. */
        public const val LINK: String = "net.justinchung.beam://sign-in?code=right"
    }
}
