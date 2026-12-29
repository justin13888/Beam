package dev.beam.android.core.media.player

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.beam_client_core.RebufferMonitor
import uniffi.beam_client_core.StallCause

/** Which stalls the core's own detector is left to count. */
@OptIn(ExperimentalCoroutinesApi::class)
class StallWatchTest {
    private val scope = TestScope()

    private var nowMs = 100_000L
    private var bufferedMs = 0L
    private var isCutOff = false
    private var isReachable = true
    private var asks = 0
    private var hold: CompletableDeferred<Unit>? = null

    private var sustained = 0
    private var reachabilityChanges = 0

    private val watch =
        StallWatch(
            rebuffers = RebufferMonitor(),
            scope = scope,
            player =
                object : StallWatch.Player {
                    override fun nowMs() = this@StallWatchTest.nowMs

                    override fun bufferedMs() = this@StallWatchTest.bufferedMs

                    override fun isCutOff() = this@StallWatchTest.isCutOff

                    override suspend fun isServerReachable(): Boolean {
                        asks++
                        hold?.await()
                        return isReachable
                    }
                },
            listener =
                object : StallWatch.Listener {
                    override fun onSustained() {
                        sustained++
                    }

                    override fun onReachabilityChanged() {
                        reachabilityChanges++
                    }

                    override fun onStallEnded(durationMs: Long) = Unit
                },
        )

    @Test
    fun `stalls on a link that is merely slow are the file's fault`() {
        repeat(3) { stall(1_000L) }

        assertTrue(sustained > 0)
        assertEquals("the server was asked first", 1, asks)
        assertEquals(List(3) { StallCause.SLOW_LINK }, causes())
    }

    @Test
    fun `stalls of a server that is gone, or of a device that is behind, are nobody's reason to switch`() {
        // Each: what makes the stall what it is, and its name in the report.
        val cases: List<Pair<() -> Unit, StallCause>> =
            listOf(
                { isCutOff = true } to StallCause.OUTAGE,
                { isReachable = false } to StallCause.OUTAGE,
                { bufferedMs = 20_000L } to StallCause.DECODER,
            )
        for ((happen, cause) in cases) {
            isCutOff = false
            isReachable = true
            bufferedMs = 0L
            watch.fileChanged()
            watch.titleChanged()
            happen()

            // Long enough each for the server to be asked, and to be sustained.
            repeat(4) { stall(16_000L) }

            assertEquals("$cause", 0, sustained)
            assertEquals(List(4) { cause }, causes())
        }
    }

    @Test
    fun `an outage leaves the slow stalls before it counted`() {
        repeat(2) { stall(1_000L) }
        isCutOff = true
        stall(1_000L)
        isCutOff = false
        assertEquals(0, sustained)

        stall(1_000L)

        assertTrue("the third slow one", sustained > 0)
    }

    @Test
    fun `a wait with no read having failed has the server asked, and asked again until it answers`() {
        isReachable = false
        watch.waitStarted()
        pass(4_500L)
        assertEquals("a moment's wait is no reason", 0, asks)

        pass(1_000L)
        assertEquals(1, asks)
        assertTrue(watch.isServerGone)

        isReachable = true
        pass(6_000L)
        assertEquals(2, asks)
        assertFalse(watch.isServerGone)
        assertEquals(2, reachabilityChanges)
    }

    @Test
    fun `a wait whose reads are known to fail asks nothing`() {
        isCutOff = true
        watch.waitStarted()
        pass(20_000L)

        assertEquals(0, asks)
    }

    @Test
    fun `an answer that comes once playback has resumed is not shown`() {
        isReachable = false
        hold = CompletableDeferred()
        watch.waitStarted()
        pass(6_000L)
        watch.waitEnded()
        hold!!.complete(Unit)
        scope.runCurrent()

        assertFalse(watch.isServerGone)
        assertEquals(0, reachabilityChanges)
    }

    private fun stall(durationMs: Long) {
        watch.waitStarted()
        watch.stallStarted()
        scope.runCurrent()
        pass(durationMs)
        watch.waitEnded()
        scope.runCurrent()
        nowMs += 2_000L
    }

    /** Time goes by as the player's own ticker sees it. */
    private fun pass(durationMs: Long) {
        repeat((durationMs / TICK_MS).toInt()) {
            nowMs += TICK_MS
            watch.tick()
            scope.runCurrent()
        }
    }

    private fun causes() = watch.report(0L).map { it.cause }

    private companion object {
        const val TICK_MS = 500L
    }
}
