import groovy.json.JsonOutput
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.TaskAction
import java.awt.image.BufferedImage
import java.io.File
import java.security.MessageDigest
import javax.imageio.ImageIO

/**
 * Turns what `mise run android:play:assets` captured on the emulator into the
 * images Play's store listing takes, in the fastlane metadata.
 *
 * Every image is checked against Play's rules ([PlayImageKind]) and re-encoded
 * without its alpha channel, since Play takes only JPEG or 24-bit PNG. The new
 * set is built beside the old one and swapped in whole, so a capture that
 * breaks a rule leaves the committed images as they were.
 *
 * `play-assets.json` beside them pins the set: the commit the app was built
 * from, and each file's SHA-256, so an image edited or swapped by hand no
 * longer matches it. The screenshots themselves are not reproducible byte for
 * byte; the commit says what they are pictures of.
 *
 * Not cacheable, for the reason PlayChangelogTask gives: its outputs sit in
 * committed source.
 */
abstract class PlayAssetsTask : DefaultTask() {
    /** What the device's captures were pulled to. */
    @get:Internal
    abstract val captures: DirectoryProperty

    /** `fastlane/metadata/android/<locale>/images`, or a preview's directory. */
    @get:Internal
    abstract val images: DirectoryProperty

    /** The full hash of the commit the app was built from. */
    @get:Input
    abstract val commit: Property<String>

    @get:Input
    abstract val productVersion: Property<String>

    /** The Android build the app ran on. */
    @get:Input
    abstract val systemImage: Property<String>

    @TaskAction
    fun write() {
        val target = images.get().asFile
        val staged = target.resolveSibling("${target.name}.new")
        staged.deleteRecursively()
        try {
            val files = PlayImageKind.entries.flatMap { kind -> stage(kind, staged) }
            staged.resolve(MANIFEST).writeText(manifest(files, staged))
            target.deleteRecursively()
            check(staged.renameTo(target)) { "could not move $staged to $target" }
        } finally {
            staged.deleteRecursively()
        }
        logger.lifecycle("playAssets: wrote $target")
    }

    /** Check and re-encode [kind]'s captures into [staged]; answers the files written. */
    private fun stage(
        kind: PlayImageKind,
        staged: File,
    ): List<File> {
        val source = captures.get().asFile.resolve(kind.path)
        val sources =
            if (kind.path.endsWith(".png")) {
                listOf(source).filter(File::isFile)
            } else {
                source.listFiles { file -> file.extension == "png" }.orEmpty().sortedBy(File::getName)
            }
        val decoded = sources.map { it to checkNotNull(ImageIO.read(it)) { "$it is not an image" } }
        val problems = kind.problems(decoded.map { (_, image) -> image.width to image.height })
        check(problems.isEmpty()) { "${kind.path}: ${problems.joinToString("; ")}" }
        return decoded.map { (file, image) ->
            val written = staged.resolve(file.relativeTo(captures.get().asFile).path)
            written.parentFile.mkdirs()
            check(ImageIO.write(opaque(image), "png", written)) { "no PNG writer" }
            check(written.length() <= kind.maxBytes) {
                "${written.name} is ${written.length()} bytes; Play takes ${kind.maxBytes}"
            }
            written
        }
    }

    private fun manifest(
        files: List<File>,
        root: File,
    ): String {
        val entries =
            files.associate { file ->
                val image = ImageIO.read(file)
                file.relativeTo(root).invariantSeparatorsPath to
                    linkedMapOf("width" to image.width, "height" to image.height, "sha256" to sha256(file))
            }
        val manifest =
            linkedMapOf(
                "commit" to commit.get(),
                "version" to productVersion.get(),
                "systemImage" to systemImage.get(),
                "files" to entries.toSortedMap(),
            )
        return JsonOutput.prettyPrint(JsonOutput.toJson(manifest)) + "\n"
    }

    private companion object {
        const val MANIFEST = "play-assets.json"
    }
}

/**
 * One slot of Play Console's store listing, with the rules its form states.
 *
 * @property path the file, or the directory of them, under `images/`.
 * @property ratios the aspect ratios it takes; empty where [exactly] fixes the size.
 * @property required ratios at least one image each has to have.
 */
internal enum class PlayImageKind(
    val path: String,
    private val count: IntRange,
    private val sides: IntRange,
    val maxBytes: Long,
    private val ratios: Set<Pair<Int, Int>> = emptySet(),
    private val required: Set<Pair<Int, Int>> = emptySet(),
    private val exactly: Pair<Int, Int>? = null,
) {
    Icon("icon.png", 1..1, 512..512, 1.mebibytes, exactly = 512 to 512),
    FeatureGraphic("featureGraphic.png", 1..1, 500..1024, 15.mebibytes, exactly = 1024 to 500),

    // At least four, with both sides at least 1080 pixels, is what Play asks
    // of an app it may promote; the form itself takes two, from 320.
    Phone("phoneScreenshots", 4..8, 1080..3840, 8.mebibytes, WIDE),
    SevenInch("sevenInchScreenshots", 1..8, 320..3840, 8.mebibytes, WIDE),
    TenInch("tenInchScreenshots", 1..8, 1080..7680, 8.mebibytes, WIDE),
    Foldable(
        "foldableScreenshots",
        3..8,
        960..3840,
        8.mebibytes,
        ratios = WIDE + setOf(4 to 3, 3 to 4, 16 to 10, 10 to 16, 1 to 1),
        required = setOf(1 to 1, 4 to 3, 10 to 16),
    ),
    ;

    /** What Play would refuse about images of these [sizes], in words; empty when nothing. */
    fun problems(sizes: List<Pair<Int, Int>>): List<String> =
        buildList {
            if (sizes.size !in count) add("${sizes.size} images, where Play takes $count")
            for (size in sizes) {
                val (width, height) = size
                if (exactly != null &&
                    size != exactly
                ) {
                    add("${width}x$height is not ${exactly.first}x${exactly.second}")
                }
                if (width !in sides || height !in sides) add("${width}x$height has a side outside $sides")
                if (ratios.isNotEmpty() &&
                    ratios.none { size.isRatio(it) }
                ) {
                    add("${width}x$height is no ratio Play takes")
                }
            }
            for (ratio in required) {
                if (sizes.none { it.isRatio(ratio) }) add("no image is ${ratio.first}:${ratio.second}")
            }
        }
}

private val WIDE = setOf(16 to 9, 9 to 16)

private val Int.mebibytes: Long get() = this * 1024L * 1024L

private fun Pair<Int, Int>.isRatio(ratio: Pair<Int, Int>): Boolean = first * ratio.second == second * ratio.first

private fun opaque(image: BufferedImage): BufferedImage {
    val opaque = BufferedImage(image.width, image.height, BufferedImage.TYPE_INT_RGB)
    val graphics = opaque.createGraphics()
    try {
        graphics.drawImage(image, 0, 0, null)
    } finally {
        graphics.dispose()
    }
    return opaque
}

private fun sha256(file: File): String =
    MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }
