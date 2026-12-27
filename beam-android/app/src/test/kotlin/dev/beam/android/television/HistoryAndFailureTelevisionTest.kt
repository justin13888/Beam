package dev.beam.android.television

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertIsFocused
import dagger.hilt.android.testing.HiltAndroidTest
import dev.beam.android.core.testing.Fixtures
import org.junit.Test
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.HistoryPage

/** Where the remote is on a television in watch history, and on a screen that fails to load (#65). */
@HiltAndroidTest
class HistoryAndFailureTelevisionTest : TelevisionAppTest() {
    @Test
    fun `watch history opens on its first row, and back from a title returns the remote to its row`() {
        playback.historyPage =
            HistoryPage(
                films.take(3).map { Fixtures.historyEntry(mediaId = it.id, media = it).copy(fileId = "file-${it.id}") },
                3uL,
                endCursor = null,
                hasNextPage = false,
            )
        onTelevision { scenario ->
            goToWatchHistory()
            press(Key.DirectionCenter)
            button("Arrival").assertIsFocused()

            press(Key.DirectionDown)
            press(Key.DirectionCenter)
            button("Play").assertIsFocused()

            back(scenario)
            button("Heat").assertIsFocused()
        }
    }

    @Test
    fun `history that fails to load puts the remote on trying again`() =
        onTelevision {
            goToWatchHistory()
            playback.failWith = offline
            press(Key.DirectionCenter)

            button("Try again").assertIsFocused()
        }

    @Test
    fun `a title that fails to load puts the remote on trying again, and then on the title`() =
        onTelevision {
            catalog.failWith = offline
            press(Key.DirectionCenter)
            button("Try again").assertIsFocused()

            catalog.failWith = null
            press(Key.DirectionCenter)
            button("Play").assertIsFocused()
        }

    private val offline = BeamException.Network("connection refused", retryable = true)

    /** Down the settings from the server in use, which is where they open. */
    private fun goToWatchHistory() {
        openTab("Settings")
        repeat(8) { if (!button("Watch history").isOn()) press(Key.DirectionDown) }
        button("Watch history").assertIsFocused()
    }
}
