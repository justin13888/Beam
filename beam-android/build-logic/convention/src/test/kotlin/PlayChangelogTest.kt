import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * [renderPlayChangelog] over CHANGELOG.md text in the shape release-please
 * writes it, the only input `mise run android:play:changelog` gives it.
 */
class PlayChangelogTest {
    private val url = "https://github.com/justin13888/beam/releases/tag/v0.2.0"

    @Test
    fun `renders only the asked version's section as plain text`() {
        val text = renderPlayChangelog(changelog = CHANGELOG, version = "0.2.0", releaseUrl = url)

        assertEquals(
            """
            Features
            • android: resume playback where you stopped
            • android: show a title's cast on its page

            Bug Fixes
            • player: keep the subtitle track after a seek
            """.trimIndent(),
            text,
        )
    }

    @Test
    fun `picks a section by its exact version, not one it prefixes`() {
        val text = renderPlayChangelog(changelog = CHANGELOG, version = "0.1.1", releaseUrl = url)

        assertEquals("Bug Fixes\n• index: stop relinking non-UTF-8 names on rescan", text)
    }

    @Test
    fun `fails for a version with no section`() {
        val error =
            assertThrows(IllegalArgumentException::class.java) {
                renderPlayChangelog(changelog = CHANGELOG, version = "0.2", releaseUrl = url)
            }
        assertEquals("CHANGELOG.md has no section for 0.2", error.message)
    }

    @Test
    fun `fails for a section with prose and no entries, as 0_1_0's baseline`() {
        val error =
            assertThrows(IllegalArgumentException::class.java) {
                renderPlayChangelog(changelog = CHANGELOG, version = "0.1.0", releaseUrl = url)
            }
        assertTrue(error.message!!, error.message!!.contains("lists no changes"))
    }

    @Test
    fun `joins an entry's wrapped lines and drops prose between groups`() {
        val changelog =
            """
            ## [0.3.0](https://github.com/justin13888/beam/compare/v0.2.0...v0.3.0) (2027-03-01)

            A paragraph addressed to readers of this file.

            ### Features

            * **android:** a long entry that release-please wrapped
              onto a second line ([abc1234](https://github.com/justin13888/beam/commit/abc1234))
            """.trimIndent()

        val text = renderPlayChangelog(changelog = changelog, version = "0.3.0", releaseUrl = url)

        assertEquals("Features\n• android: a long entry that release-please wrapped onto a second line", text)
    }

    @Test
    fun `cuts a section over Play's limit at a whole entry and links the full notes`() {
        val entries =
            (1..30).joinToString("\n") { n ->
                "* **android:** change number $n to the app " +
                    "([#${600 + n}](https://github.com/justin13888/beam/issues/${600 + n})) " +
                    "([abcdef$n](https://github.com/justin13888/beam/commit/abcdef$n))"
            }
        val changelog =
            "## [0.4.0](https://github.com/justin13888/beam/compare/v0.3.0...v0.4.0) (2027-04-01)\n\n" +
                "### Features\n\n$entries\n\n### Bug Fixes\n\n* **player:** a fix that does not fit\n"

        val text = renderPlayChangelog(changelog = changelog, version = "0.4.0", releaseUrl = url)

        assertTrue(text.codePointCount(0, text.length) <= PLAY_CHANGELOG_LIMIT)
        assertTrue(text, text.endsWith("\n…\nFull notes: $url"))
        assertTrue(text, text.startsWith("Features\n• android: change number 1 to the app\n"))
        val body = text.removeSuffix("\n…\nFull notes: $url")
        // Every kept line is a whole entry, in order, with no group heading
        // left heading nothing.
        val kept = body.lines().drop(1)
        assertTrue(kept.size in 2 until 30)
        kept.forEachIndexed { index, line -> assertEquals("• android: change number ${index + 1} to the app", line) }
        assertFalse(text, text.contains("Bug Fixes"))
        assertFalse(text, text.contains("](") || text.contains("**"))
    }

    @Test
    fun `a cut that leaves a group heading with no entries drops the heading`() {
        // The heading fits beside the footer; its only entry does not.
        val changelog =
            "## 0.4.1\n\n### Features\n\n* a short feature\n\n### Bug Fixes\n\n* ${"y".repeat(PLAY_CHANGELOG_LIMIT)}\n"

        val text = renderPlayChangelog(changelog = changelog, version = "0.4.1", releaseUrl = url)

        assertEquals("Features\n• a short feature\n…\nFull notes: $url", text)
    }

    @Test
    fun `a section exactly at the limit is kept whole`() {
        val prefix = "• "
        val line = "x".repeat(PLAY_CHANGELOG_LIMIT - prefix.length)
        val changelog = "## 0.5.0\n\n* $line\n"

        val text = renderPlayChangelog(changelog = changelog, version = "0.5.0", releaseUrl = url)

        assertEquals(prefix + line, text)
    }

    private companion object {
        val CHANGELOG =
            """
            # Changelog

            This file is generated by [release-please](https://github.com/googleapis/release-please).

            ## [0.2.0](https://github.com/justin13888/beam/compare/v0.1.1...v0.2.0) (2027-02-01)


            ### Features

            * **android:** resume playback where you stopped ([#540](https://github.com/justin13888/beam/issues/540)) ([1a2b3c4](https://github.com/justin13888/beam/commit/1a2b3c4d5e6f))
            * **android:** show a title's cast on its page ([9f8e7d6](https://github.com/justin13888/beam/commit/9f8e7d6)), closes [#541](https://github.com/justin13888/beam/issues/541) [#542](https://github.com/justin13888/beam/issues/542)


            ### Bug Fixes

            * **player:** keep the subtitle track after a seek ([0a1b2c3](https://github.com/justin13888/beam/commit/0a1b2c3))

            ## [0.1.10](https://github.com/justin13888/beam/compare/v0.1.1...v0.1.10) (2027-01-20)


            ### Bug Fixes

            * **server:** a fix that only 0.1.10 carries ([7c6d5e4](https://github.com/justin13888/beam/commit/7c6d5e4))

            ## [0.1.1](https://github.com/justin13888/beam/compare/v0.1.0...v0.1.1) (2027-01-15)


            ### Bug Fixes

            * **index:** stop relinking non-UTF-8 names on rescan ([bf166c5](https://github.com/justin13888/beam/commit/bf166c5))

            ## 0.1.0

            Baseline. Beam's pre-1.0 development predates automated release engineering; that history lives in
            the git log rather than here. Every release from this version onward is recorded in this file.
            """.trimIndent()
    }
}
