import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** [playReleaseStatus] over what the repository variable can hold. */
class PlayReleaseStatusTest {
    @Test
    fun `an unset variable publishes`() {
        assertEquals("COMPLETED", playReleaseStatus(null))
        assertEquals("COMPLETED", playReleaseStatus(""))
    }

    @Test
    fun `an app that is still a draft uploads a draft`() {
        assertEquals("DRAFT", playReleaseStatus("DRAFT"))
        assertEquals("DRAFT", playReleaseStatus("draft\n"))
    }

    @Test
    fun `a status that needs a rollout fraction, or is misspelt, is refused`() {
        for (value in listOf("IN_PROGRESS", "HALTED", "COMPLETE")) {
            assertThrows(IllegalArgumentException::class.java) { playReleaseStatus(value) }
        }
    }
}
