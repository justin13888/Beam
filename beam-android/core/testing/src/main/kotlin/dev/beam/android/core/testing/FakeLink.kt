package dev.beam.android.core.testing

import kotlinx.coroutines.CompletableDeferred

/** The link to the server, as [FakePlaybackRepository] measures and remembers it. */
public abstract class FakeLink {
    /** The speed of each network's link, once measured. */
    public val linkSpeeds: MutableMap<String, ULong> = mutableMapOf()

    /** The speed of each network's link, measured too long ago for a first play to go by. */
    public val oldLinkSpeeds: MutableMap<String, ULong> = mutableMapOf()

    /** What measuring a link finds; null where it finds nothing. */
    public var measuredBps: ULong? = null

    /** Every network measured, in order. */
    public val measurements: MutableList<String> = mutableListOf()

    /** When set, a measurement holds its answer until this completes. */
    public var measureHold: CompletableDeferred<Unit>? = null

    public suspend fun linkSpeed(
        network: String,
        mayMeasure: Boolean,
    ): ULong? {
        linkSpeeds[network]?.let { return it }
        if (!mayMeasure) return null
        measurements += network
        measureHold?.await()
        return measuredBps?.also { linkSpeeds[network] = it }
    }

    public suspend fun linkSpeedWhilePlaying(network: String): ULong? = linkSpeeds[network] ?: oldLinkSpeeds[network]
}
