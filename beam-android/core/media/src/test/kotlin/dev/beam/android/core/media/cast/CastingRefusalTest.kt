// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.cast

import androidx.media3.common.util.UnstableApi
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** What the television is left with when it cannot have what was asked for. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class CastingRefusalTest : CastingTestCase() {
    @Test
    fun `a title with no version it can play is refused, and stays on the phone`() =
        runTest {
            playback.sourceList = listOf(Fixtures.source(FILE_ID))
            val player = player(backgroundScope)
            player.play(REQUEST)

            connected.value = LIVING_ROOM
            settle()
            assertNotNull(player.state.value.error)
            assertTrue(television.given.isEmpty() && playback.grantRequests.isEmpty())

            connected.value = null
            settle()
            assertNull(player.state.value.error)
            assertEquals("still loaded, where it was", START_MS, exoPlayer.currentPosition)
        }

    @Test
    fun `a next title no version of which it can play stops the television on the last`() =
        casting { player ->
            playback.sourceList = listOf(Fixtures.source("file-2"))

            player.play(NEXT)
            settle()

            assertEquals(0, television.mediaItemCount)
            assertNotNull(player.state.value.error)
        }

    @Test
    fun `a next title the server gives no link to stops the television on the last`() =
        casting { player ->
            playback.sourceList = listOf(playable("file-2"))
            playback.grantFailure = offline()

            player.play(NEXT)
            settle()

            assertEquals(0, television.mediaItemCount)
            assertNotNull(player.state.value.error)

            playback.grantFailure = null
            player.play(NEXT)
            assertEquals("and is given the next once there is one", "file-2", television.currentMediaItem?.mediaId)
        }
}
