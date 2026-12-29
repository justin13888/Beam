package dev.beam.android.core.media.player

import dev.beam.android.core.media.session.PlaybackSessionConnector
import uniffi.beam_client_core.RebufferMonitorInterface

/** Never calls a stall sustained, and so never loads the native core for one. */
internal object NeverSustained : RebufferMonitorInterface {
    override fun stallStarted(nowMs: ULong): Boolean = false

    override fun stallEnded(nowMs: ULong): Boolean = false

    override fun poll(nowMs: ULong): Boolean = false

    override fun excuseStall() = Unit

    override fun reset() = Unit
}

/** For the tests about the player alone, which publish no media session. */
internal object NoPlaybackSession : PlaybackSessionConnector {
    override fun open() = Unit

    override fun close() = Unit
}
