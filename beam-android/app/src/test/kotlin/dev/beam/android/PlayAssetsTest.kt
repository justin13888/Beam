package dev.beam.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.security.MessageDigest

/**
 * The images the Play listing sends are the ones `mise run android:play:assets`
 * took, all of them and nothing else, of the commit their manifest names.
 *
 * `PlayAssetsTask` holds each image to Play's rules before it writes any, so
 * an image that is still the one it wrote is one Play accepts.
 */
class PlayAssetsTest {
    private val images = File(checkNotNull(System.getProperty("beam.play.metadata"))).resolve("en-US/images")
    private val manifest = images.resolve("play-assets.json").readText()

    @Test
    fun `the committed images are exactly the ones the manifest lists`() {
        val listed = FILE.findAll(manifest).associate { it.groupValues[1] to it.groupValues[2] }
        val committed =
            images
                .walk()
                .filter { it.isFile && it.name != "play-assets.json" }
                .associate { it.relativeTo(images).invariantSeparatorsPath to sha256(it) }

        assertTrue("the manifest lists no images", listed.isNotEmpty())
        assertEquals(
            "take them again with `mise run android:play:assets`",
            listed.toSortedMap(),
            committed.toSortedMap(),
        )
    }

    @Test
    fun `the manifest names a full, clean commit`() {
        // A preview's ends in `-dirty`, and is not for committing.
        assertTrue(Regex("\"commit\": \"[0-9a-f]{40}\"").containsMatchIn(manifest))
    }

    private fun sha256(file: File): String =
        MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }

    private companion object {
        /** One entry of `files`: its path, and the hash that ends it. */
        val FILE = Regex("\"([^\"]+\\.png)\": \\{[^}]*\"sha256\": \"([0-9a-f]{64})\"")
    }
}
