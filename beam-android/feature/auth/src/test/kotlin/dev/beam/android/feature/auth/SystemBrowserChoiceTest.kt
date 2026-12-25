package dev.beam.android.feature.auth

import android.app.Activity
import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
import androidx.browser.customtabs.CustomTabsService
import androidx.core.net.toUri
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/**
 * Which of the browsers on the device sign-in opens (ADR-0024), asked of the
 * platform's package manager with each kind installed.
 */
@RunWith(RobolectricTestRunner::class)
class SystemBrowserChoiceTest {
    private val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
    private val packages = shadowOf(activity.packageManager)

    @Test
    fun `another browser is used where the default has no Custom Tabs`() {
        makeDefault(PLAIN)
        supportCustomTabs(CHROME)

        assertOpensIn(CHROME)
    }

    @Test
    fun `the default browser is used where it has Custom Tabs`() {
        supportCustomTabs(CHROME)
        supportCustomTabs(OTHER)
        makeDefault(OTHER)

        assertOpensIn(OTHER)
    }

    @Test
    fun `no browser is opened where none has Custom Tabs`() {
        makeDefault(PLAIN)

        assertFalse(PlatformBrowserAvailability(activity).hasSystemBrowser())
        assertFalse(activity.openInSystemBrowser(URL))
        assertNull(shadowOf(activity).nextStartedActivity)
    }

    private fun assertOpensIn(browser: String) {
        assertTrue(PlatformBrowserAvailability(activity).hasSystemBrowser())
        assertTrue(activity.openInSystemBrowser(URL))
        val opened = shadowOf(activity).nextStartedActivity
        assertEquals(browser, opened.`package`)
        assertEquals(URL, opened.dataString)
    }

    /** Installs [name] as what opens a web page. */
    private fun makeDefault(name: String) {
        val component = ComponentName(name, "$name.Main")
        packages.addActivityIfNotPresent(component)
        packages.addIntentFilterForActivity(
            component,
            IntentFilter(Intent.ACTION_VIEW).apply {
                addCategory(Intent.CATEGORY_DEFAULT)
                addCategory(Intent.CATEGORY_BROWSABLE)
                addDataScheme("http")
                addDataScheme("https")
            },
        )
        val page = Intent(Intent.ACTION_VIEW, URL.toUri())
        assertEquals(
            name,
            activity.packageManager
                .resolveActivity(page, 0)
                ?.activityInfo
                ?.packageName,
        )
    }

    /** Installs [name]'s Custom Tabs service. */
    private fun supportCustomTabs(name: String) {
        val component = ComponentName(name, "$name.CustomTabs")
        packages.addServiceIfNotPresent(component)
        packages.addIntentFilterForService(
            component,
            IntentFilter(CustomTabsService.ACTION_CUSTOM_TABS_CONNECTION),
        )
    }

    private companion object {
        const val CHROME = "com.android.chrome"
        const val OTHER = "org.example.browser"
        const val PLAIN = "org.example.plain"
        const val URL = "https://beam.example.com/v1/auth/login"
    }
}
