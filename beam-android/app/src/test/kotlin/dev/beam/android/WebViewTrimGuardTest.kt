package dev.beam.android

import android.app.Application
import android.content.ComponentCallbacks2
import android.content.ComponentCallbacks2.TRIM_MEMORY_BACKGROUND
import android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN
import android.content.res.Configuration
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/** The background trim reaches WebView except where WebView would abort on it (#606). */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class WebViewTrimGuardTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun `only a count of more shared than resident pages is impossible`() {
        val cases =
            mapOf(
                "4400000 30000 20000 5 0 90000 0\n" to false,
                "4400000 20000 30000 5 0 90000 0\n" to true,
                "4400000 20000 20000 5 0 90000 0\n" to false,
                "4400000 20000 20001" to true,
                "4400000 20000" to false,
                "4400000 resident 30000 5 0 90000 0\n" to false,
                "4400000 20000 shared 5 0 90000 0\n" to false,
                "not a statm line" to false,
                "\n" to false,
                "" to false,
            )

        assertEquals(cases, cases.mapValues { (statm, _) -> sharesMoreThanResident(statm) })
    }

    @Test
    fun `the background trim is withheld from what registered with the application`() {
        assertEquals(emptyList<Int>(), received(IMPOSSIBLE, TRIM_MEMORY_BACKGROUND))
    }

    @Test
    fun `no other trim is withheld`() {
        assertEquals(listOf(TRIM_MEMORY_UI_HIDDEN), received(IMPOSSIBLE, TRIM_MEMORY_UI_HIDDEN))
    }

    @Test
    fun `a process counted correctly gets every trim`() {
        val levels = listOf(TRIM_MEMORY_UI_HIDDEN, TRIM_MEMORY_BACKGROUND)
        assertEquals(levels, received(HEALTHY, *levels.toIntArray()))
    }

    @Test
    fun `a count that cannot be read withholds nothing`() {
        assertEquals(listOf(TRIM_MEMORY_BACKGROUND), received(statm = null, TRIM_MEMORY_BACKGROUND))
    }

    /** Which of [levels] a callback registered as WebView's is receives, where the kernel counts [statm]. */
    private fun received(
        statm: String?,
        vararg levels: Int,
    ): List<Int> {
        val received = mutableListOf<Int>()
        val application = BeamApplication()
        application.statm = File(folder.root, "statm").apply { if (statm != null) writeText(statm) }
        application.registerComponentCallbacks(
            object : ComponentCallbacks2 {
                override fun onTrimMemory(level: Int) {
                    received += level
                }

                override fun onConfigurationChanged(newConfig: Configuration) = Unit

                @Deprecated("Deprecated in Java")
                override fun onLowMemory() = Unit
            },
        )
        levels.forEach(application::onTrimMemory)
        return received
    }

    private companion object {
        const val HEALTHY = "4400000 30000 20000 5 0 90000 0\n"
        const val IMPOSSIBLE = "4400000 20000 30000 5 0 90000 0\n"
    }
}
