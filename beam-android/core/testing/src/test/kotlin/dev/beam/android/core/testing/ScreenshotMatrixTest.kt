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
    fun `a store screen adds its content at the store sizes and nothing else`() {
        val plain = ScreenshotMatrix.cases().map { it.name }
        val store = ScreenshotMatrix.cases(store = true).map { it.name }

        assertEquals(store.distinct(), store)
        assertEquals(listOf("content-store-phone", "content-store-tablet"), store - plain.toSet())
        assertEquals(plain, store.filter { it in plain })
    }

    @Test
    fun `a store variant changes only the device`() {
        val baseline = ScreenshotMatrix.Baseline
        for (variant in ScreenshotMatrix.StoreVariants) {
            assertEquals(baseline.copy(device = variant.device), variant)
        }
    }

    @Test
    fun `a screen with no content state records only its baselines`() {
        val cases = ScreenshotMatrix.cases(setOf(ScreenState.Loading, ScreenState.Error))

        assertEquals(listOf("loading", "error"), cases.map { it.name })
    }
}
