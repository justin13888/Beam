import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** [PlayImageKind.problems]: what stops a capture from reaching the listing. */
class PlayImageKindTest {
    private val folded = 1080 to 1728
    private val square = 2160 to 2160
    private val unfolded = 2208 to 1656

    @Test
    fun `a foldable set needs the folded, square and unfolded screens`() {
        assertTrue(PlayImageKind.Foldable.problems(listOf(folded, square, unfolded)).isEmpty())
        assertEquals(
            listOf("no image is 1:1"),
            PlayImageKind.Foldable.problems(listOf(folded, unfolded, unfolded)),
        )
    }

    @Test
    fun `a screenshot a pixel off its ratio is refused`() {
        val portrait = 1080 to 1920
        assertTrue(PlayImageKind.Phone.problems(List(4) { portrait }).isEmpty())
        assertEquals(1, PlayImageKind.Phone.problems(List(3) { portrait } + (1080 to 1921)).size)
    }

    @Test
    fun `a missing or surplus image is refused`() {
        assertEquals(1, PlayImageKind.Icon.problems(emptyList()).size)
        assertEquals(1, PlayImageKind.Phone.problems(List(9) { 1080 to 1920 }).size)
    }

    @Test
    fun `an image under Play's smallest side is refused`() {
        assertEquals(1, PlayImageKind.TenInch.problems(listOf(1280 to 720)).size)
    }

    @Test
    fun `the feature graphic is one size only`() {
        assertTrue(PlayImageKind.FeatureGraphic.problems(listOf(1024 to 500)).isEmpty())
        assertEquals(1, PlayImageKind.FeatureGraphic.problems(listOf(1000 to 500)).size)
    }
}
