import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** [versionCodeFor]: the order Android installs by and Play accepts uploads in. */
class VersionCodeTest {
    @Test
    fun `codes rise from one release to the next`() {
        val released =
            listOf(
                "0.1.0",
                "0.2.0-rc.1",
                "0.2.0-rc.2",
                "0.2.0-rc.10",
                "0.2.0-rc.98",
                "0.2.0",
                "0.2.1-rc.1",
                "0.2.1",
                "0.2.99",
                "0.3.0-rc.1",
                "0.99.99",
                "1.0.0-rc.1",
                "1.0.0",
            )
        val codes = released.map(::versionCodeFor)

        assertEquals("each release needs a code of its own, in order", codes.distinct().sorted(), codes)
    }

    @Test
    fun `the documented codes`() {
        // Play and installed apps have seen these: changing one is a break.
        assertEquals(10_099, versionCodeFor("0.1.0"))
        assertEquals(20_001, versionCodeFor("0.2.0-rc.1"))
        assertEquals(20_099, versionCodeFor("0.2.0"))
    }

    @Test
    fun `a version whose code would collide or sort wrongly is refused`() {
        val refused =
            listOf(
                "0.2.0-rc.0",
                "0.2.0-rc.99",
                "0.2.0-beta.1",
                "0.2.0-rc1",
                "0.2.0-rc.1.1",
                "0.2.0+build",
                "0.100.0",
                "0.2.100",
                "0.2",
                "2101.0.0",
                "",
            )
        for (version in refused) {
            assertThrows("$version was given a code", IllegalArgumentException::class.java) {
                versionCodeFor(version)
            }
        }
    }
}
