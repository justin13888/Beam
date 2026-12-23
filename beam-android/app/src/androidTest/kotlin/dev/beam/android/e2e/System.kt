package dev.beam.android.e2e

import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import dev.beam.android.core.ui.ACCESS_LOCAL_NETWORK
import dev.beam.android.core.ui.LOCAL_NETWORK_PERMISSION_API
import java.util.regex.Pattern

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

/**
 * The system's permission prompt's allow button, in whichever permission
 * controller the image ships -- AOSP's or Google's.
 */
private val allowButton = By.res(Pattern.compile(".*permissioncontroller:id/permission_allow_button"))

/**
 * Whether connecting would first meet the local network permission prompt
 * (#552): an API 37 device on which the app does not yet hold it.
 */
internal fun isLocalNetworkPermissionPending(): Boolean {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    return Build.VERSION.SDK_INT >= LOCAL_NETWORK_PERMISSION_API &&
        context.checkSelfPermission(ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED
}

/** Whether the system is asking for a permission right now. */
internal fun isPermissionPromptShown(): Boolean = device.hasObject(allowButton)

/**
 * Allow the local network permission, as a viewer would, where the app is
 * about to ask for it; a device that does not ask is left alone.
 *
 * The prompt is the permission controller's window, not the app's, so it is
 * tapped through UiAutomator. Waits for the grant to land before returning,
 * so the connection behind the prompt is the one the journey then watches.
 */
internal fun allowLocalNetworkIfAsked() {
    if (!isLocalNetworkPermissionPending()) return
    val allow =
        checkNotNull(device.wait(Until.findObject(allowButton), AppDriver.SYSTEM_TIMEOUT_MS)) {
            "the local network permission was not asked for (${device.currentPackageName} is in front)"
        }
    allow.click()
    check(device.wait(Until.gone(allowButton), AppDriver.SYSTEM_TIMEOUT_MS)) {
        "the permission prompt did not close"
    }
    check(!isLocalNetworkPermissionPending()) { "allowing the prompt did not grant $ACCESS_LOCAL_NETWORK" }
}
