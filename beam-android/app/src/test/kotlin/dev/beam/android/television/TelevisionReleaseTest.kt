package dev.beam.android.television

import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

/**
 * A television lists the debug build and not the release one (#65): nobody has
 * tried the app on a real television yet, and Play offers a release to
 * televisions as soon as it carries the launcher entry.
 *
 * The release manifest is the merged one, whose path app/build.gradle.kts
 * passes; the debug one is the manifest this test runs under.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class TelevisionReleaseTest {
    private val packages = ApplicationProvider.getApplicationContext<HiltTestApplication>().packageManager

    @Test
    fun `a release build offers a television nothing to launch`() {
        val manifest = File(checkNotNull(System.getProperty("beam.play.releaseManifest"))).readText()

        assertTrue("the release manifest has its phone launcher entry", manifest.contains(Intent.CATEGORY_LAUNCHER))
        val declared =
            listOf("leanback", "LEANBACK_LAUNCHER", "banner").filter { manifest.contains(it, ignoreCase = true) }
        assertEquals("what the release manifest declares for televisions", emptyList<String>(), declared)
    }

    @Test
    fun `a debug build is in a television's launcher, with a banner`() {
        val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LEANBACK_LAUNCHER)

        val listed = packages.queryIntentActivities(launcher, 0).single().activityInfo

        assertEquals(MainActivity::class.java.name, listed.name)
        assertTrue("the launcher entry has a banner", listed.bannerResource != 0)
    }
}
