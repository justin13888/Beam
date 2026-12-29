package dev.beam.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element
import java.io.File
import javax.xml.parsers.DocumentBuilderFactory

/**
 * What Play Console is given outside the binary holds to what Play enforces
 * and to what the binary really does (#537).
 *
 * The paths come from app/build.gradle.kts, which also declares them as the
 * test task's inputs: the fastlane metadata, docs/android/data-safety.md, and
 * the release variant's merged manifest -- the manifest Play reads, which
 * carries every permission a library adds as well as the app's own.
 */
class PlayListingTest {
    private val metadata = File(property("beam.play.metadata"))
    private val dataSafety = File(property("beam.play.dataSafety"))
    private val releaseManifest = File(property("beam.play.releaseManifest"))

    @Test
    fun `every permission the release build requests is answered in the data-safety document, and nothing else`() {
        val requested = requestedPermissions(releaseManifest)
        val answered = answeredPermissions(dataSafety.readText())
        assertTrue("the release manifest requests no permission at all, so it was not read", requested.isNotEmpty())
        assertEquals(
            "docs/android/data-safety.md must answer for exactly the permissions the release manifest requests",
            requested.sorted(),
            answered.sorted(),
        )
    }

    /**
     * Google's logging library finds where to send in `backend:` metadata, and
     * drops what it is given when there is none.
     */
    @Test
    fun `the Cast library's usage log has nowhere to go`() {
        val names = androidNames(releaseManifest, "meta-data")
        assertTrue("the release manifest has no metadata at all, so it was not read", names.isNotEmpty())
        assertEquals(emptyList<String>(), names.filter { it.startsWith("backend:") })
    }

    @Test
    fun `every listing field is present and within Play's length limit`() {
        val locales = metadata.listFiles { file -> file.isDirectory }.orEmpty()
        assertTrue("no locale under $metadata", locales.isNotEmpty())
        for (locale in locales) {
            for ((name, limit) in FIELD_LIMITS) {
                val field = locale.resolve(name)
                assertTrue("${locale.name} has no $name", field.isFile)
                assertWithinLimit(field, limit)
            }
            val changelogs = locale.resolve("changelogs").listFiles { file -> file.extension == "txt" }.orEmpty()
            assertTrue("${locale.name} has no changelog", changelogs.isNotEmpty())
            for (changelog in changelogs) {
                assertTrue(
                    "${changelog.name} must be named for a version code, or default.txt",
                    changelog.nameWithoutExtension == "default" || changelog.nameWithoutExtension.toIntOrNull() != null,
                )
                assertWithinLimit(changelog, CHANGELOG_LIMIT)
            }
        }
    }

    private fun assertWithinLimit(
        field: File,
        limit: Int,
    ) {
        // fastlane and Play both trim the surrounding whitespace, and Play
        // counts characters, not UTF-16 units or bytes.
        val text = field.readText().trim()
        val length = text.codePointCount(0, text.length)
        assertTrue("${field.path} is empty", length > 0)
        assertTrue("${field.path} is $length characters; Play allows $limit", length <= limit)
    }

    private companion object {
        /** Play Console's limits for the main store listing's text fields. */
        val FIELD_LIMITS =
            mapOf(
                "title.txt" to 30,
                "short_description.txt" to 80,
                "full_description.txt" to 4000,
            )

        /** Play's limit for a release's "What's new" text. */
        const val CHANGELOG_LIMIT = 500

        fun property(name: String): String =
            checkNotNull(System.getProperty(name)) {
                "$name is not set; see app/build.gradle.kts"
            }

        fun requestedPermissions(manifest: File): List<String> =
            androidNames(manifest, "uses-permission", "uses-permission-sdk-23")

        /** The `android:name` of every element with one of [tags]. */
        fun androidNames(
            manifest: File,
            vararg tags: String,
        ): List<String> {
            val document =
                DocumentBuilderFactory
                    .newInstance()
                    .apply {
                        isNamespaceAware = true
                    }.newDocumentBuilder()
                    .parse(manifest)
            return tags.flatMap { tag ->
                val nodes = document.getElementsByTagName(tag)
                (0 until nodes.length).map { index ->
                    (nodes.item(index) as Element).getAttributeNS(ANDROID_NAMESPACE, "name")
                }
            }
        }

        /**
         * The permissions the document's `## Permissions` table answers for:
         * the backticked name in the first cell of each row.
         */
        fun answeredPermissions(document: String): List<String> {
            val section =
                document
                    .substringAfter("\n## Permissions\n", missingDelimiterValue = "")
                    .substringBefore("\n## ")
            assertTrue("data-safety.md has no ## Permissions section", section.isNotEmpty())
            return section
                .lineSequence()
                .mapNotNull { line -> PERMISSION_ROW.find(line)?.groupValues?.get(1) }
                .toList()
        }

        val PERMISSION_ROW = Regex("""^\|\s*`([A-Za-z0-9_.]+)`\s*\|""")

        const val ANDROID_NAMESPACE = "http://schemas.android.com/apk/res/android"
    }
}
