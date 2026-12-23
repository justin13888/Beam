package dev.beam.android

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.awt.image.BufferedImage
import java.io.File
import javax.imageio.ImageIO

/**
 * Every store screenshot in the fastlane metadata is a screenshot-matrix
 * reference, and one Play accepts (#537).
 *
 * A store screenshot's name names its reference: `3_explore-content-store-phone.png`
 * is `feature/explore/src/test/screenshots/explore-content-store-phone.png`,
 * which `android:screenshot` verifies against the screen. Holding the two
 * equal pixel for pixel means a re-recorded reference fails here until
 * `mise run android:play:screenshots` is run, so the listing cannot show a
 * screen the app no longer draws.
 */
class PlayStoreScreenshotsTest {
    private val metadata = File(property("beam.play.metadata"))
    private val features = File(property("beam.play.features"))

    @Test
    fun `every store screenshot is its matrix reference, opaque, at a size Play accepts`() {
        val locales = metadata.listFiles { file -> file.isDirectory }.orEmpty()
        assertTrue("no locale under $metadata", locales.isNotEmpty())
        for (locale in locales) {
            for (kind in Kind.entries) {
                val screenshots =
                    locale
                        .resolve("images/${kind.directory}")
                        .listFiles { file -> file.extension == "png" }
                        .orEmpty()
                        .sorted()
                assertTrue(
                    "${locale.name} has ${screenshots.size} ${kind.directory}; Play takes ${kind.count}",
                    screenshots.size in kind.count,
                )
                for (screenshot in screenshots) {
                    assertScreenshot(screenshot, kind)
                }
            }
        }
    }

    private fun assertScreenshot(
        screenshot: File,
        kind: Kind,
    ) {
        val (order, reference) = screenshot.nameWithoutExtension.split('_', limit = 2)
        assertTrue("${screenshot.name} must start with its position", order.toIntOrNull() != null)
        val source = features.resolve("${reference.substringBefore('-')}/src/test/screenshots/$reference.png")
        assertTrue("${screenshot.name} names no matrix reference: $source", source.isFile)
        assertTrue("${screenshot.name} is over Play's 8 MB", screenshot.length() <= MAX_BYTES)

        val store = ImageIO.read(screenshot)
        // Play takes JPEG or 24-bit PNG: no alpha channel.
        assertFalse("${screenshot.name} has an alpha channel", store.colorModel.hasAlpha())
        val (width, height) = store.width to store.height
        assertTrue(
            "${screenshot.name} is ${width}x$height, not ${kind.ratioWidth}:${kind.ratioHeight}",
            width * kind.ratioHeight == height * kind.ratioWidth,
        )
        for (side in listOf(width, height)) {
            assertTrue("${screenshot.name}: a side of $side px is outside ${kind.sides}", side in kind.sides)
        }

        val matrix = ImageIO.read(source)
        assertEquals("${screenshot.name} is not the size of $reference", matrix.width to matrix.height, width to height)
        val expected = pixels(matrix)
        assertTrue("$reference is not opaque, so it has no single store rendering", expected.all { it ushr 24 == 0xFF })
        assertArrayEquals(
            "${screenshot.name} differs from $reference; run `mise run android:play:screenshots`",
            expected,
            pixels(store),
        )
    }

    /**
     * Play's rules for one kind of store screenshot: how many, the range each
     * side must be in, and the aspect ratio -- 9:16 or 16:9, of which the
     * listing uses portrait phones and landscape tablets.
     */
    private enum class Kind(
        val directory: String,
        val count: IntRange,
        val sides: IntRange,
        val ratioWidth: Int,
        val ratioHeight: Int,
    ) {
        Phone("phoneScreenshots", 2..8, 320..3840, ratioWidth = 9, ratioHeight = 16),
        TenInchTablet("tenInchScreenshots", 1..8, 1080..7680, ratioWidth = 16, ratioHeight = 9),
    }

    private companion object {
        const val MAX_BYTES = 8L * 1024 * 1024

        fun property(name: String): String =
            checkNotNull(System.getProperty(name)) {
                "$name is not set; see app/build.gradle.kts"
            }

        /** Every pixel as opaque-or-not ARGB, independent of how it is stored. */
        fun pixels(image: BufferedImage): IntArray = image.getRGB(0, 0, image.width, image.height, null, 0, image.width)
    }
}
