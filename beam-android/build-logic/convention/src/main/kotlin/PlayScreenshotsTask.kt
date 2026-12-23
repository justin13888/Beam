import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.TaskAction
import java.awt.image.BufferedImage
import java.io.File
import javax.imageio.ImageIO

/**
 * Copies the screenshot matrix's content states into the fastlane metadata
 * as Play's store screenshots (#537).
 *
 * Each listed reference -- `home-content` is
 * `feature/home/src/test/screenshots/home-content.png` -- is written as
 * `<n>_<reference>.png`, numbered so Play shows them in the listed order, and
 * re-encoded without its alpha channel: Play takes only JPEG or 24-bit PNG.
 * PlayListingTest holds each store screenshot to the reference its name
 * names, pixel for pixel, so re-recording the matrix without running this
 * fails `android:test`.
 *
 * Not cacheable, for the reason PlayChangelogTask gives: its outputs sit in
 * committed source. The directory it clears is its own, though -- nothing but
 * this task writes a screenshot there.
 */
abstract class PlayScreenshotsTask : DefaultTask() {
    /**
     * `beam-android/feature`, holding each module's screenshot references.
     * Internal rather than an input: the task declares no outputs and always
     * runs, and fingerprinting the directory would walk every module's build
     * tree.
     */
    @get:Internal
    abstract val features: DirectoryProperty

    @get:Input
    abstract val phone: ListProperty<String>

    @get:Input
    abstract val tablet: ListProperty<String>

    /** `fastlane/metadata/android/<locale>/images`. */
    @get:Internal
    abstract val images: DirectoryProperty

    @TaskAction
    fun write() {
        val images = images.get().asFile
        write(phone.get(), images.resolve("phoneScreenshots"))
        write(tablet.get(), images.resolve("tenInchScreenshots"))
    }

    private fun write(
        references: List<String>,
        directory: File,
    ) {
        directory.deleteRecursively()
        directory.mkdirs()
        references.forEachIndexed { index, reference ->
            val screen = reference.substringBefore('-')
            val source = features.get().asFile.resolve("$screen/src/test/screenshots/$reference.png")
            check(source.isFile) { "no screenshot reference at $source" }
            val image = ImageIO.read(source)
            val opaque = BufferedImage(image.width, image.height, BufferedImage.TYPE_INT_RGB)
            val graphics = opaque.createGraphics()
            try {
                graphics.drawImage(image, 0, 0, null)
            } finally {
                graphics.dispose()
            }
            check(ImageIO.write(opaque, "png", directory.resolve("${index + 1}_$reference.png"))) { "no PNG writer" }
        }
    }
}
