package dev.beam.android.core.testing

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * The matrix keeps the two promises its references rely on: no two cases
 * write the same file, and every content variant moves exactly one axis off
 * the baseline, so a diff in it names its cause.
 */
class ScreenshotMatrixTest {
    @Test
    fun `no two cases of a screen share a reference`() {
        val names = ScreenshotMatrix.cases().map { it.name }

        assertEquals(names.distinct(), names)
    }

    @Test
    fun `every content variant moves exactly one axis`() {
        val baseline = ScreenshotMatrix.Baseline
        for (variant in ScreenshotMatrix.ContentVariants) {
            val moved =
                listOf(
                    variant.device != baseline.device,
                    variant.darkTheme != baseline.darkTheme,
                    variant.fontScale != baseline.fontScale,
                    variant.rtlPseudoLocale != baseline.rtlPseudoLocale,
                ).count { it }

            assertEquals("$variant moves $moved axes", 1, moved)
        }
    }

    @Test
    fun `a screen with no content state records only its baselines`() {
        val cases = ScreenshotMatrix.cases(setOf(ScreenState.Loading, ScreenState.Error))

        assertEquals(listOf("loading", "error"), cases.map { it.name })
    }
}
