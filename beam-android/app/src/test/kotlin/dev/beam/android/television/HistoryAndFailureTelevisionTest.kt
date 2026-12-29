package dev.beam.android.television

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertIsFocused
import dagger.hilt.android.testing.HiltAndroidTest
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.CompletableDeferred
import org.junit.Test
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.HistoryPage

/** Where the remote is on a television in watch history, and on a screen that fails to load (#65). */
@HiltAndroidTest
class HistoryAndFailureTelevisionTest : TelevisionAppTest() {
    @Test
    fun `watch history opens on its first row, and back from a title returns the remote to its row`() {
        watchThreeFilms()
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
    fun `history that fails to load puts the remote on trying again, and then on its first row`() {
        watchThreeFilms()
        onTelevision {
            goToWatchHistory()
            playback.failWith = offline
            press(Key.DirectionCenter)
            button("Try again").assertIsFocused()

            playback.failWith = null
            press(Key.DirectionCenter)
            button("Arrival").assertIsFocused()
        }
    }

    @Test
    fun `history that fails again puts the remote back on trying again, and then on its first row`() {
        watchThreeFilms()
        onTelevision {
            goToWatchHistory()
            playback.failWith = offline
            press(Key.DirectionCenter)

            // Each retry is in flight for a while, with no button to be on.
            retryHistory { button("Try again").assertIsFocused() }
            playback.failWith = null
            retryHistory { button("Arrival").assertIsFocused() }
        }
    }

    @Test
    fun `home that fails to load puts the remote on trying again, and then on the first title`() {
        catalog.failWith = offline
        onTelevision {
            button("Try again").assertIsFocused()

            catalog.failWith = null
            press(Key.DirectionCenter)
            tile("Arrival").assertIsFocused()
        }
    }

    @Test
    fun `explore that fails to load puts the remote on trying again, and then on the first title`() =
        onTelevision {
            catalog.failWith = offline
            openTab("Explore")
            button("Try again").assertIsFocused()

            catalog.failWith = null
            press(Key.DirectionCenter)
            tile("Arrival").assertIsFocused()
        }

    @Test
    fun `trying again after moving about the failed screen still puts the remote on the first title`() {
        catalog.failWith = offline
        onTelevision {
            press(Key.DirectionLeft)
            tab("Home").assertIsFocused()
            press(Key.DirectionRight)
            button("Try again").assertIsFocused()

            catalog.failWith = null
            press(Key.DirectionCenter)
            tile("Arrival").assertIsFocused()
        }
    }

    @Test
    fun `a filter whose results fail to load leaves the remote on the filter`() =
        onTelevision {
            openTab("Explore")
            press(Key.DirectionUp)
            // Past collections, people and the sort.
            repeat(3) { press(Key.DirectionRight) }
            button("Movies").assertIsFocused()

            // Nothing matches, so the failure has the screen to itself.
            catalog.pages = listOf(Fixtures.page(items = emptyList()))
            press(Key.DirectionCenter)
            catalog.failWith = offline
            press(Key.DirectionCenter)

            button("Try again").assertExists()
            button("Movies").assertIsFocused()
        }

    @Test
    fun `libraries that fail to load put the remote on trying again, and then on the first library`() =
        onTelevision {
            catalog.failWith = offline
            openTab("Libraries")
            button("Try again").assertIsFocused()

            catalog.failWith = null
            press(Key.DirectionCenter)
            button("Cinema").assertIsFocused()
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

    /** Tries again, and lets the answer in only once the button has gone. */
    private fun retryHistory(answered: () -> Unit) {
        val hold = CompletableDeferred<Unit>()
        playback.historyHold = hold
        press(Key.DirectionCenter)
        button("Try again").assertDoesNotExist()
        hold.complete(Unit)
        settle()
        answered()
    }

    private fun watchThreeFilms() {
        playback.historyPage =
            HistoryPage(
                films.take(3).map { Fixtures.historyEntry(mediaId = it.id, media = it).copy(fileId = "file-${it.id}") },
                3uL,
                endCursor = null,
                hasNextPage = false,
            )
    }

    /** Down the settings from the server in use, which is where they open. */
    private fun goToWatchHistory() {
        openTab("Settings")
        repeat(8) { if (!button("Watch history").isOn()) press(Key.DirectionDown) }
        button("Watch history").assertIsFocused()
    }
}
