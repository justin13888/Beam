package dev.beam.android

import android.app.Application
import android.content.pm.ApplicationInfo
import android.content.res.XmlResourceParser
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.xmlpull.v1.XmlPullParser

/**
 * No backup or device transfer carries the session secret, the trusted
 * certificate fingerprints or downloaded media off the device (#530).
 *
 * Reads the merged manifest and the compiled rules the app actually ships --
 * `data_extraction_rules` for Android 12+ and `backup_rules` for earlier --
 * through the resources Robolectric loads, rather than the source XML.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class BackupRulesTest {
    private val context: Application = ApplicationProvider.getApplicationContext()

    @Test
    fun `auto backup is off`() {
        assertEquals(
            "android:allowBackup must stay false",
            0,
            context.applicationInfo.flags and ApplicationInfo.FLAG_ALLOW_BACKUP,
        )
    }

    @Test
    fun `every storage domain is excluded from cloud backup, device transfer and legacy full backup`() {
        val rules = parseRules()
        for (section in SECTIONS) {
            val excluded =
                rules
                    .excludes(section)
                    .filter { it.path == "." }
                    .map { it.domain }
                    .toSet()
            assertEquals("$section must exclude every domain whole", DOMAINS, excluded)
            assertTrue("$section must include nothing", rules.includes(section).isEmpty())
        }
    }

    @Test
    fun `credential, pin and download paths are excluded`() {
        val rules = parseRules()
        // Where the app keeps them: the DataStore file holding the session
        // secret, the certificate pins and the server list (FfiModule), the
        // download cache (BeamDownloadManager.cache), the artwork beside it
        // (DownloadArtwork) and Media3's download index.
        val sensitive =
            listOf(
                Rule("file", "datastore/beam.preferences_pb"),
                Rule("file", "downloads/"),
                Rule("file", "download-artwork/"),
                Rule("database", "exoplayer_internal.db"),
            )
        for (section in SECTIONS) {
            for (path in sensitive) {
                assertTrue("$section leaks $path", rules.isExcluded(section, path))
            }
        }
    }

    private data class Rule(
        val domain: String,
        val path: String,
    )

    private class Rules(
        private val bySection: Map<String, List<Pair<String, Rule>>>,
    ) {
        fun excludes(section: String): List<Rule> = rulesOf(section, "exclude")

        fun includes(section: String): List<Rule> = rulesOf(section, "include")

        /** Excluded when an exclude in the same domain names it, a parent of it, or the domain root. */
        fun isExcluded(
            section: String,
            target: Rule,
        ): Boolean =
            excludes(section).any { rule ->
                rule.domain == target.domain &&
                    (
                        rule.path == "." || target.path == rule.path ||
                            target.path.startsWith(rule.path.trimEnd('/') + "/")
                    )
            }

        private fun rulesOf(
            section: String,
            kind: String,
        ): List<Rule> = bySection[section].orEmpty().filter { it.first == kind }.map { it.second }
    }

    /**
     * Both rule files as one: the Android 12+ `data_extraction_rules` holds a
     * `cloud-backup` and a `device-transfer` section, and the Android 11 and
     * earlier `backup_rules` is a single `full-backup-content` section.
     */
    private fun parseRules(): Rules {
        val bySection = mutableMapOf<String, MutableList<Pair<String, Rule>>>()
        parseInto(context.resources.getXml(R.xml.data_extraction_rules), bySection)
        parseInto(context.resources.getXml(R.xml.backup_rules), bySection)
        assertEquals("every section must be present", SECTIONS, bySection.keys)
        return Rules(bySection)
    }

    private fun parseInto(
        parser: XmlResourceParser,
        bySection: MutableMap<String, MutableList<Pair<String, Rule>>>,
    ) {
        var section: String? = null
        parser.use {
            while (it.next() != XmlPullParser.END_DOCUMENT) {
                if (it.eventType == XmlPullParser.START_TAG) {
                    when (it.name) {
                        in SECTIONS -> {
                            section = it.name
                        }

                        "include", "exclude" -> {
                            val owner = checkNotNull(section) { "<${it.name}> outside a section" }
                            val rule = Rule(it.getAttributeValue(null, "domain"), it.getAttributeValue(null, "path"))
                            bySection.getOrPut(owner) { mutableListOf() } += it.name to rule
                        }
                    }
                }
            }
        }
    }

    private companion object {
        val SECTIONS = setOf("cloud-backup", "device-transfer", "full-backup-content")

        /** Every domain the backup rules formats define. */
        val DOMAINS =
            setOf(
                "root",
                "file",
                "database",
                "sharedpref",
                "external",
                "device_root",
                "device_file",
                "device_database",
                "device_sharedpref",
            )
    }
}
