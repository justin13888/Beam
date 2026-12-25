package dev.beam.android.core.ffi.demo

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import uniffi.beam_client_core.ServerSummary
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Whether the app is showing the demo: bundled sample data, with no server,
 * account or network (#615).
 *
 * While it is on, every repository a screen injects answers from the demo
 * instead of the core, which keeps its servers, sessions, downloads and queued
 * progress exactly as they were. Held in memory only: what the viewer changes
 * in the demo goes when they leave it, and each visit starts afresh.
 */
@Singleton
public class DemoMode
    @Inject
    constructor() {
        private val active = MutableStateFlow(false)

        /** Whether the demo is on. */
        public val isActive: StateFlow<Boolean> = active.asStateFlow()

        /** How many times the demo has been entered, which tells one visit's data from the last's. */
        internal var visit: Int = 0
            private set

        /** Show the demo. From here on, everything a screen asks is answered by it. */
        public fun enter() {
            if (active.value) return
            visit++
            active.value = true
        }

        /** Go back to the viewer's own servers. */
        public fun leave() {
            active.value = false
        }
    }

/** Whether this is the demo rather than a server of the viewer's. */
public val ServerSummary.isDemo: Boolean
    get() = id == DEMO_SERVER_ID

/**
 * What every identifier in the demo starts with. A server's are UUIDs, so an
 * identifier alone says which side it belongs to, even after the viewer has
 * moved between them.
 */
internal const val DEMO_ID_PREFIX = "demo:"

internal const val DEMO_SERVER_ID = DEMO_ID_PREFIX + "server"

/** Whether this names something in the demo. */
internal val String.isDemoId: Boolean
    get() = startsWith(DEMO_ID_PREFIX)
