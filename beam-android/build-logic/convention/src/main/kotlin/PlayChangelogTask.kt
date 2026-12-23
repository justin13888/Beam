import org.gradle.api.DefaultTask
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.OutputFile
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction

/**
 * Writes Play's "What's new" text for one release from the section
 * release-please wrote for it in CHANGELOG.md (#537).
 *
 * The file is `changelogs/<versionCode>.txt` in the fastlane metadata, the
 * name fastlane supply and F-Droid look a release's notes up by. Commit
 * hashes, issue links and markdown are dropped, since Play shows plain text,
 * and a section longer than Play's 500 characters keeps the lines that fit
 * and ends with a link to the full notes on the GitHub release. Only
 * release-please's grouped entries are notes: prose in a section is dropped,
 * and a section with no entries -- the hand-written 0.1.0 baseline -- fails
 * the task, since that release's notes are written by hand.
 *
 * Not cacheable, and its output is the one file rather than the directory:
 * the directory is committed source holding every other release's notes, and
 * Gradle clears an output directory before restoring it from the cache.
 */
abstract class PlayChangelogTask : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val changelog: RegularFileProperty

    /** The product version, as release-please heads its section. */
    @get:Input
    abstract val productVersion: Property<String>

    /** Where the full notes for [productVersion] are, for a section cut short. */
    @get:Input
    abstract val releaseUrl: Property<String>

    /** `changelogs/<versionCode>.txt`. */
    @get:OutputFile
    abstract val output: RegularFileProperty

    @TaskAction
    fun write() {
        val text =
            renderPlayChangelog(
                changelog = changelog.get().asFile.readText(),
                version = productVersion.get(),
                releaseUrl = releaseUrl.get(),
            )
        output.get().asFile.writeText(text + "\n")
    }
}

/** Play's limit on a release's "What's new" text, in characters. */
const val PLAY_CHANGELOG_LIMIT = 500

/**
 * The plain-text notes for [version] from a release-please CHANGELOG.md,
 * within [PLAY_CHANGELOG_LIMIT] characters.
 */
fun renderPlayChangelog(
    changelog: String,
    version: String,
    releaseUrl: String,
): String {
    val lines = changelog.lines()
    val start = lines.indexOfFirst { isSectionFor(it, version) }
    require(start >= 0) { "CHANGELOG.md has no section for $version" }
    val rendered = mutableListOf<String>()
    var items = 0
    var continues = false
    for (line in lines.drop(start + 1).takeWhile { !it.startsWith("## ") }) {
        val heading = line.startsWith("### ")
        val item = line.startsWith("* ") || line.startsWith("- ")
        val text = plainText(line)
        if (text.isEmpty()) {
            continues = false
            continue
        }
        if (!heading && !item) {
            // A wrapped line of the same item: Play wraps for itself, so it
            // joins the line before. Prose outside any item is not one of
            // release-please's entries -- the hand-written 0.1.0 baseline
            // addresses readers of CHANGELOG.md, not Play's -- so it is
            // dropped.
            if (continues) rendered[rendered.lastIndex] = rendered.last() + " " + text
            continue
        }
        // A blank line before each group but the first, as release-please
        // separates them.
        if (heading && rendered.isNotEmpty()) rendered += ""
        rendered += text
        continues = item
        if (item) items++
    }
    require(items > 0) {
        "CHANGELOG.md's section for $version lists no changes; write its fastlane changelog by hand"
    }

    val whole = rendered.joinToString("\n")
    if (characters(whole) <= PLAY_CHANGELOG_LIMIT) return whole
    val footer = "\n…\nFull notes: $releaseUrl"
    val kept = mutableListOf<String>()
    for (line in rendered) {
        if (characters((kept + line).joinToString("\n") + footer) > PLAY_CHANGELOG_LIMIT) break
        kept += line
    }
    // A group heading whose items were all cut would head nothing.
    while (kept.isNotEmpty() && !kept.last().startsWith(ITEM)) kept.removeAt(kept.lastIndex)
    val head = kept.joinToString("\n").trimEnd()
    return if (head.isEmpty()) "Full notes: $releaseUrl" else head + footer
}

/** `## 0.1.0` or release-please's `## [0.2.0](compare-url) (date)`. */
private fun isSectionFor(
    line: String,
    version: String,
): Boolean {
    if (!line.startsWith("## ")) return false
    val rest = line.removePrefix("## ").removePrefix("[")
    if (!rest.startsWith(version)) return false
    val next = rest.getOrNull(version.length)
    return next == null || next == ']' || next == ' '
}

private val COMMIT_LINK = Regex("""\s*\(\[[0-9a-f]{7,40}]\([^)]*\)\)""")
private val ISSUE_LINK = Regex("""\s*\(\[#\d+]\([^)]*\)\)""")

// release-please separates several closed issues with a space (", closes
// [#1](url) [#2](url)"); a comma is accepted too.
private val CLOSES = Regex(""",?\s*closes\s+\[#\d+]\([^)]*\)(,?\s*\[#\d+]\([^)]*\))*""", RegexOption.IGNORE_CASE)
private val LINK = Regex("""\[([^\]]*)]\([^)]*\)""")
private val SPACES = Regex("""\s+""")

/** How a release-please entry starts in Play's plain text. */
private const val ITEM = "• "

private fun plainText(line: String): String {
    var text =
        line
            .replace(COMMIT_LINK, "")
            .replace(CLOSES, "")
            .replace(ISSUE_LINK, "")
            .replace(LINK, "$1")
            .replace("**", "")
            .trim()
    text =
        when {
            text.startsWith("### ") -> text.removePrefix("### ")
            text.startsWith("* ") || text.startsWith("- ") -> ITEM + text.drop(2)
            else -> text
        }
    return text.replace(SPACES, " ").trim()
}

private fun characters(text: String): Int = text.codePointCount(0, text.length)
