package dev.beam.android.benchmark.journeys

import androidx.test.platform.app.InstrumentationRegistry

/** The app the journeys drive: the release build, which has no id suffix. */
public const val TARGET_PACKAGE: String = "dev.beam.android"

/**
 * The stack `scripts/android-e2e.sh --profile` and `--benchmark` start, as
 * they tell the instrumentation: the same server, Dex and certificate the
 * end-to-end journeys use (`app/src/androidTest/.../E2eStack.kt`), with a
 * library large enough that its grid scrolls. Dex's addresses and accounts
 * are `:testing:dex`'s, which both read.
 *
 * Every address is the one the emulator dials: its host's loopback is
 * `10.0.2.2`.
 */
public object Stack {
    private fun argument(name: String): String? =
        InstrumentationRegistry
            .getArguments()
            .getString(name)
            ?.takeIf { it.isNotBlank() }

    private fun required(name: String): String =
        checkNotNull(argument(name)) {
            "the instrumentation argument $name is not set; run this with `mise run android:benchmark` " +
                "or `mise run android:baselineprofile`, which start the stack the journeys sign in to"
        }

    /** The server the journeys sign in to. */
    public val server: String get() = required("beamServerA")

    /** The SHA-256 of the stack's one self-signed certificate, in hex. */
    public val certificateSha256: String get() = required("beamCertificateSha256")

    /** The library the script fills with enough titles to scroll (`BEAM_LIBRARIES`). */
    public const val LIBRARY: String = "Films"

    /**
     * What every catalogue title the script renders for the grid starts
     * with: `Beam Benchmark 001` and on.
     */
    public const val CATALOGUE_TITLE_PREFIX: String = "Beam Benchmark"
}
