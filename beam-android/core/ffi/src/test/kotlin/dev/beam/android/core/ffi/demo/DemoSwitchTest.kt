package dev.beam.android.core.ffi.demo

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.FakeSessionRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.StartFailureCause

/**
 * Moving between the viewer's own servers and the demo: each side answers only
 * while it is shown, and nothing done in the demo reaches the other.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class DemoSwitchTest {
    private val mode = DemoMode()
    private val worlds = DemoWorlds(mode, ApplicationProvider.getApplicationContext())

    private val realServers = FakeServerRepository(listOf(Fixtures.server(isActive = true)), restored = true)
    private val servers = SwitchedServerRepository(mode, realServers, DemoServerRepository(worlds))
    private val realPlayback = FakePlaybackRepository()
    private val playback = SwitchedPlaybackRepository(mode, realPlayback, DemoPlaybackRepository(worlds))

    @Test
    fun `the server list follows the demo in and out`() =
        runTest {
            val seen = mutableListOf<List<ServerSummary>>()
            backgroundScope.launch { servers.servers.collect { seen += it } }
            testScheduler.runCurrent()
            assertEquals(listOf(Fixtures.server().id), seen.last().map { it.id })

            mode.enter()
            testScheduler.runCurrent()
            assertTrue(seen.last().single().isDemo)
            assertTrue(servers.activeServer()?.isDemo == true)

            mode.leave()
            testScheduler.runCurrent()
            assertEquals(listOf(Fixtures.server().id), seen.last().map { it.id })
            assertFalse(servers.activeServer()?.isDemo == true)
        }

    @Test
    fun `a last position reported as the demo closes goes to no server`() =
        runTest {
            mode.enter()
            val entry = playback.continueWatching(null).first()
            mode.leave()

            playback.reportProgress(entry.fileId, 30.0, entry.durationSecs, force = true)
            assertEquals(emptyList<Any>(), realPlayback.reportedProgress)

            playback.reportProgress("a-server-file", 30.0, 60.0, force = true)
            assertEquals(1, realPlayback.reportedProgress.size)
        }

    @Test
    fun `a position in a server's file is kept for the server though the demo is shown by then`() =
        runTest {
            mode.enter()
            playback.reportProgress("a-server-file", 30.0, 60.0, force = true)
            assertEquals(1, realPlayback.reportedProgress.size)
        }

    @Test
    fun `telemetry never mentions the demo, nor is sent during it`() =
        runTest {
            val real = FakeTelemetryRepository()
            val telemetry = SwitchedTelemetryRepository(mode, real)
            mode.enter()
            val fileId = playback.continueWatching(null).first().fileId

            assertEquals(0u, telemetry.recordStart(fileId, 0u))
            telemetry.recordStartFailure(fileId, StartFailureCause.Network, null)
            telemetry.recordRebuffer(fileId, 1_000uL)
            telemetry.flush()

            assertEquals(emptyList<Any>(), real.allEvents)
            assertEquals(0, real.flushCount)
        }

    @Test
    fun `sessions ended and languages chosen in the demo leave the viewer's account alone`() =
        runTest {
            val real = FakeSessionRepository()
            val sessions = SwitchedSessionRepository(mode, real, DemoSessionRepository(worlds))
            val ownSessions = real.deviceSessions.toList()
            val ownLanguages = real.languages
            val chosen = ownLanguages.copy(audioLanguages = listOf("jpn"))

            mode.enter()
            // One of the viewer's own, which only their server could end.
            sessions.revoke(ownSessions.first().id)
            sessions.setLanguagePreferences(chosen)
            assertEquals(chosen, sessions.languagePreferences())
            sessions.logoutEverywhere()

            assertEquals(ownSessions, real.deviceSessions)
            assertEquals(ownLanguages, real.languages)
            assertFalse(real.loggedOutEverywhere)

            mode.leave()
            assertEquals(ownSessions, sessions.sessions())
            assertEquals(ownLanguages, sessions.languagePreferences())
        }

    @Test
    fun `settings start as the device's and go back to them`() =
        runTest {
            val real = FakePreferencesRepository()
            val preferences = SwitchedPreferencesRepository(mode, real, worlds)
            real.update { it.copy(themeMode = ThemeMode.Light) }

            mode.enter()
            assertEquals(ThemeMode.Light, preferences.preferences.first().themeMode)
            preferences.update { it.copy(themeMode = ThemeMode.Dark) }
            assertEquals(ThemeMode.Dark, preferences.preferences.first().themeMode)

            mode.leave()
            assertEquals(ThemeMode.Light, preferences.preferences.first().themeMode)
            assertEquals(ThemeMode.Light, real.current.themeMode)
        }

    @Test
    fun `what is done in one visit is gone in the next`() =
        runTest {
            mode.enter()
            val before = playback.continueWatching(null).map { it.fileId }
            playback.markWatched(playback.continueWatching(null).first().mediaId)
            assertFalse(playback.continueWatching(null).map { it.fileId } == before)

            mode.leave()
            mode.enter()
            assertEquals(before, playback.continueWatching(null).map { it.fileId })
        }
}
