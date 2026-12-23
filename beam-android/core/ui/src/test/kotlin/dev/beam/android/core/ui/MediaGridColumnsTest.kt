package dev.beam.android.core.ui

import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The catalog grid counts its columns by the width class of its room (#533),
 * and never lets a poster fall below the legible minimum to do it.
 */
class MediaGridColumnsTest {
    @Test
    fun `each width class gets its own column count`() {
        // `width to columns`, one row either side of each breakpoint.
        val cases =
            listOf(
                368f to 2,
                599f to 2,
                600f to 3,
                839f to 3,
                840f to 5,
                1199f to 5,
                1200f to 6,
                1599f to 6,
                1600f to 8,
            )

        for ((width, expected) in cases) {
            assertEquals("columns across ${width}dp", expected, mediaGridColumns(width, SPACING))
        }
    }

    @Test
    fun `a window too narrow for its class's columns gets fewer, and never none`() {
        assertEquals("a 200dp split-screen sliver", 1, mediaGridColumns(200f, SPACING))
        assertEquals("no room at all", 1, mediaGridColumns(0f, SPACING))
        assertEquals("a width the layout should never send", 1, mediaGridColumns(-10f, SPACING))
    }

    @Test
    fun `no poster is narrower than the minimum, and wider room never means fewer columns`() {
        var previous = 0
        for (width in BeamSizes.GridPosterMinWidth.value.toInt()..MAX_WIDTH) {
            val columns = mediaGridColumns(width.toFloat(), SPACING)
            val tile = (width - SPACING * (columns - 1)) / columns

            assertTrue("a ${tile}dp poster across ${width}dp", tile >= BeamSizes.GridPosterMinWidth.value)
            assertTrue("$columns columns across ${width}dp, after $previous", columns >= previous)
            previous = columns
        }
    }

    private companion object {
        // The spacing the grid lays its columns out with.
        val SPACING = BeamSpacing.Compact.value
        const val MAX_WIDTH = 2_400
    }
}
