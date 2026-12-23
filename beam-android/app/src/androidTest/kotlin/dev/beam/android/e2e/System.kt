package dev.beam.android.e2e

import android.content.Intent
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until

// The system around the app, driven through UiAutomator: what Compose's test
// rule cannot reach, because it is not the app's own window.

private val device: UiDevice
    get() = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())

/**
 * Leave the app for the home screen, as the home gesture does.
 *
 * Waits for the app to leave the screen rather than for the launcher to come
 * up: package visibility hides the launcher from the test, which resolves the
 * home intent to Settings' fallback instead.
 */
internal fun pressHome() {
    val app = InstrumentationRegistry.getInstrumentation().targetContext.packageName
    device.pressHome()
    check(device.wait(Until.gone(By.pkg(app)), AppDriver.SYSTEM_TIMEOUT_MS)) {
        "the app is still on screen after going home (${device.currentPackageName} is in front)"
    }
}

/** Come back to the app from the launcher, onto the task it left. */
internal fun returnToApp() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val launch =
        checkNotNull(context.packageManager.getLaunchIntentForPackage(context.packageName)) {
            "the app has no launcher activity"
        }
    context.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    check(device.wait(Until.hasObject(By.pkg(context.packageName)), AppDriver.SYSTEM_TIMEOUT_MS)) {
        "the app did not come back to the front"
    }
}
