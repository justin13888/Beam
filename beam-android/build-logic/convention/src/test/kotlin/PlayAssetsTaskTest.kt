import org.gradle.testfixtures.ProjectBuilder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.awt.image.BufferedImage
import java.io.File
import javax.imageio.ImageIO

/** [PlayAssetsTask]: the committed images change all together or not at all. */
class PlayAssetsTaskTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val captures by lazy { folder.newFolder("captures") }
    private val images by lazy { folder.newFolder("images") }
    private val stale by lazy { images.resolve("phoneScreenshots/9_old.png") }

    private val task by lazy {
        val project = ProjectBuilder.builder().withProjectDir(folder.newFolder("project")).build()
        project.tasks.register("playAssets", PlayAssetsTask::class.java).get().also {
            it.captures.set(captures)
            it.images.set(images)
            it.commit.set("0123456789abcdef0123456789abcdef01234567")
            it.productVersion.set("1.2.3")
            it.systemImage.set("an/emulator:17")
        }
    }

    @Before
    fun aSetIsCommittedAndANewOneCaptured() {
        stale.parentFile.mkdirs()
        stale.writeText("the committed screenshot")
        capture("icon.png", 512, 512)
        capture("featureGraphic.png", 1024, 500)
        repeat(4) { capture("phoneScreenshots/$it.png", 1080, 1920) }
        capture("sevenInchScreenshots/1.png", 1080, 1920)
        capture("tenInchScreenshots/1.png", 2560, 1440)
        capture("foldableScreenshots/1.png", 1080, 1728)
        capture("foldableScreenshots/2.png", 2160, 2160)
        capture("foldableScreenshots/3.png", 2208, 1656)
    }

    @Test
    fun `a full set replaces the committed one and names its commit`() {
        task.write()

        assertFalse(stale.exists())
        assertFalse(ImageIO.read(images.resolve("icon.png")).colorModel.hasAlpha())
        val manifest = images.resolve("play-assets.json").readText()
        assertTrue(manifest.contains("0123456789abcdef0123456789abcdef01234567"))
        val written =
            images.walk().filter { it.extension == "png" }.map {
                it
                    .relativeTo(
                        images,
                    ).invariantSeparatorsPath
            }
        assertEquals(11, written.count { manifest.contains("\"$it\"") })
    }

    @Test
    fun `a set Play would refuse leaves the committed one alone`() {
        // The last kind checked, so every other image has been staged by then.
        capture("foldableScreenshots/2.png", 2160, 2161)

        assertThrows(IllegalStateException::class.java) { task.write() }

        assertEquals("the committed screenshot", stale.readText())
        assertEquals(listOf("phoneScreenshots"), images.list()?.toList())
        assertFalse(File(images.path + ".new").exists())
    }

    private fun capture(
        path: String,
        width: Int,
        height: Int,
    ) {
        val file = captures.resolve(path)
        file.parentFile.mkdirs()
        ImageIO.write(BufferedImage(width, height, BufferedImage.TYPE_INT_ARGB), "png", file)
    }
}
