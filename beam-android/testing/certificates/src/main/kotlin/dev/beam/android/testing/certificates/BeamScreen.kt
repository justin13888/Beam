package dev.beam.android.testing.certificates

import android.annotation.SuppressLint
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.Direction
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import java.util.regex.Pattern

/** The app under test: the debug build, whose id has a suffix, unless the script names the release build. */
internal val APP: String =
    InstrumentationRegistry.getArguments().getString("beamApp") ?: "dev.beam.android.debug"

/** The device's screen, and the app on it, by what it says. */
internal class BeamScreen {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val strings = instrumentation.context.packageManager.getResourcesForApplication(APP)
    private val screensDir = InstrumentationRegistry.getArguments().getString("beamScreensDir")
    private var step = 0

    // By name, because the ids are the app's and not this APK's.
    @SuppressLint("DiscouragedApi")
    fun string(name: String): String {
        val id = strings.getIdentifier(name, "string", APP)
        check(id != 0) { "$APP has no string resource $name" }
        return strings.getString(id)
    }

    fun labelled(name: String): BySelector = By.pkg(APP).text(string(name))

    fun described(name: String): BySelector = By.pkg(APP).desc(string(name))

    /** The object [selector] finds, once it is drawn. */
    fun await(
        selector: BySelector,
        what: String,
    ): UiObject2 =
        checkNotNull(device.wait(Until.findObject(selector), TIMEOUT_MS)) {
            capture("missing")
            "$what never appeared (${device.currentPackageName} is in front)"
        }

    fun all(selector: BySelector): List<UiObject2> = device.findObjects(selector)

    /** What the app says that [text] matches, once it says it. */
    fun awaitText(
        text: Pattern,
        what: String,
    ): String = await(By.pkg(APP).text(text), what).text

    fun home() {
        device.pressHome()
        awaitGone(By.pkg(APP).depth(0), "the app")
    }

    fun back() {
        device.pressBack()
    }

    fun awaitGone(
        selector: BySelector,
        what: String,
    ) {
        check(device.wait(Until.gone(selector), TIMEOUT_MS)) {
            capture("still-there")
            "$what is still on screen"
        }
    }

    /** Scroll the app's list down until [selector] is drawn. */
    fun scrollTo(
        selector: BySelector,
        what: String,
    ): UiObject2 {
        await(By.pkg(APP).scrollable(true), "a list to scroll")
        repeat(MAX_SCROLLS) {
            device.findObject(selector)?.let { return it }
            device.findObject(By.pkg(APP).scrollable(true))?.scroll(Direction.DOWN, SCROLL_SHARE)
        }
        return await(selector, what)
    }

    /** Stop the app dead, as the system does for memory, and open it from the launcher. */
    fun restartApp() {
        shell("am force-stop $APP")
        val launch =
            checkNotNull(instrumentation.context.packageManager.getLaunchIntentForPackage(APP)) {
                "$APP has no launcher activity"
            }
        instrumentation.context.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        await(By.pkg(APP).depth(0), "the app")
    }

    /** Choose [alias] in Android's own certificate picker, which is a window of the key chain's and not the app's. */
    fun pickCertificate(alias: String) {
        await(By.pkg(KEY_CHAIN).text(alias), "$alias in Android's certificate picker").click()
        capture("picker")
        await(By.pkg(KEY_CHAIN).res("android:id/button1"), "the picker's button").click()
        awaitGone(By.pkg(KEY_CHAIN), "Android's certificate picker")
    }

    /**
     * Wait for a picture inside [selector]'s bounds: the fixture's poster is a
     * frame of a colour test pattern, and nothing the app draws in its place
     * is that colourful.
     */
    fun awaitPicture(selector: BySelector) {
        val drawn =
            device.wait({ picture(it.findObject(selector)) }, TIMEOUT_MS)
        check(drawn == true) {
            capture("missing")
            "the poster was never drawn"
        }
    }

    private fun picture(card: UiObject2?): Boolean {
        val bounds = card?.visibleBounds ?: return false
        val screen = instrumentation.uiAutomation.takeScreenshot()?.copy(Bitmap.Config.ARGB_8888, false) ?: return false
        val hues = mutableSetOf<Int>()
        val hsv = FloatArray(3)
        for (x in bounds.left until bounds.right step SAMPLE_PX) {
            for (y in bounds.top until bounds.bottom step SAMPLE_PX) {
                if (x >= screen.width || y >= screen.height) continue
                Color.colorToHSV(screen.getPixel(x, y), hsv)
                if (hsv[1] > VIVID && hsv[2] > VIVID) hues += (hsv[0] / HUE_BAND).toInt()
            }
        }
        return hues.size >= COLOURFUL
    }

    /** A screenshot of this step, beside the other journeys'. */
    fun capture(name: String) {
        step += 1
        if (screensDir != null) shell("screencap -p %s/6-certificates-%02d-%s.png".format(screensDir, step, name))
    }

    private companion object {
        const val KEY_CHAIN = "com.android.keychain"

        /** A screen waiting on the server or the identity provider, on a slow emulator. */
        const val TIMEOUT_MS = 90_000L
        const val MAX_SCROLLS = 12
        const val SCROLL_SHARE = 0.6f
        const val SAMPLE_PX = 6
        const val VIVID = 0.6f

        /** The colour wheel in twelfths, of which the test pattern shows most. */
        const val HUE_BAND = 30f
        const val COLOURFUL = 4
    }
}
