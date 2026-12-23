package dev.beam.android.testing.dex

import androidx.test.platform.app.InstrumentationRegistry

/**
 * Dex as `scripts/android-e2e.sh` starts it, as the script tells the
 * instrumentation -- for the end-to-end journeys, the baseline profile's
 * generators and the macrobenchmarks alike, which all sign in to the same
 * stack.
 *
 * Every address is the one the emulator dials: its host's loopback is
 * `10.0.2.2`. The defaults are the script's own, so a run started from an IDE
 * against a stack the script left up needs no more than the certificate's
 * fingerprint, which each caller reads with its own advice on how to run it.
 */
public object DexStack {
    private fun argument(
        name: String,
        default: String,
    ): String =
        InstrumentationRegistry
            .getArguments()
            .getString(name)
            ?.takeIf { it.isNotBlank() }
            ?: default

    /** Dex, behind the same TLS terminator as the servers. */
    public val dex: String get() = argument("beamDex", "https://10.0.2.2:5558")

    /**
     * Dex's issuer, which every address Dex hands out starts with -- and which
     * the emulator cannot dial, so [DexBrowser] swaps it for [dex].
     */
    public val issuer: String get() = argument("beamIssuer", "http://dex.beam.localhost:5556/dex")
}

/** A Dex static user from `dex/config.yaml`. */
public data class Account(
    val email: String,
    val password: String,
)

/** The static user in the `beam-admin` group. */
public val ADMIN: Account = Account(email = "admin@beam.localhost", password = "password")

/** The static user in no group. */
public val VIEWER: Account = Account(email = "user@beam.localhost", password = "password")
