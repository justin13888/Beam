package dev.beam.android.benchmark.journeys

import android.annotation.SuppressLint
import android.content.res.Resources
import androidx.benchmark.macro.MacrobenchmarkScope
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.Condition
import androidx.test.uiautomator.Direction
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import dev.beam.android.testing.dex.ADMIN
import dev.beam.android.testing.dex.DexBrowser
import dev.beam.android.testing.dex.stackClient
import java.util.regex.Pattern

/**
 * Cold start to the first screen the app draws.
 *
 * Without a stored session that is sign-in; with one it should be Home, but
 * the shell still lands on sign-in first (#553). Either way it is the screen
 * a viewer waits for, and the one `StartupTimingMetric` times.
 */
public fun MacrobenchmarkScope.startToFirstScreen() {
    pressHome()
    startActivityAndWait()
    check(device.wait(Until.hasObject(By.pkg(TARGET_PACKAGE).depth(0)), UI_TIMEOUT_MS)) {
        "the app drew nothing within ${UI_TIMEOUT_MS}ms of starting"
    }
}

/**
 * Signed in to [Stack.server], however the app opened: on the navigation
 * bar already, or asking which server to connect to.
 *
 * Answers the certificate prompt the stack's self-signed certificate raises,
 * takes the device-code way in -- the in-app browser is the first one on a
 * phone -- and approves the code at Dex from the test process, as the
 * end-to-end tier's `AppDriver.signIn` does.
 */
public fun MacrobenchmarkScope.signedIn() {
    val strings = AppStrings()
    val libraries = By.text(strings["nav_libraries"])
    val address = By.clazz("android.widget.EditText").pkg(TARGET_PACKAGE)
    val connect = By.text(strings["auth_connect"])
    val trust = By.text(strings["auth_trust_accept"])
    val withCode = By.text(strings["auth_sign_in_with_code"])
    val code = By.text(USER_CODE)

    check(device.wait(Until.hasObject(By.pkg(TARGET_PACKAGE).depth(0)), UI_TIMEOUT_MS)) { "the app is not open" }
    var approved = false
    // Each pass answers one step: connect, trust, the code's way in, the
    // code. Bounded, so a step that never moves the app on fails the journey
    // instead of looping on it.
    repeat(MAX_SIGN_IN_STEPS) {
        val drawn = device.wait(anyOf(libraries, address, trust, withCode, code), NETWORK_TIMEOUT_MS)
        check(drawn == true) { "the app showed neither its navigation nor a step of sign-in" }
        when {
            device.hasObject(libraries) -> {
                return
            }

            device.hasObject(trust) -> {
                device.findObject(trust).click()
                device.wait(Until.gone(trust), UI_TIMEOUT_MS)
            }

            device.hasObject(code) -> {
                check(!approved) { "the app asked for a second code after the first was approved" }
                DexBrowser(stackClient(Stack.certificateSha256)).approve(device.findObject(code).text, ADMIN)
                approved = true
                check(device.wait(Until.hasObject(libraries), NETWORK_TIMEOUT_MS)) {
                    "the approved sign-in never reached the navigation"
                }
            }

            device.hasObject(withCode) -> {
                device.findObject(withCode).click()
                device.wait(Until.gone(withCode), UI_TIMEOUT_MS)
            }

            device.hasObject(address) -> {
                device.findObject(address).text = Stack.server
                device.findObject(connect).click()
                device.wait(Until.gone(connect), NETWORK_TIMEOUT_MS)
            }
        }
    }
    error("sign-in took more than $MAX_SIGN_IN_STEPS steps without reaching the navigation")
}

/** Libraries, then [Stack.LIBRARY]: its grid of posters, drawn. */
public fun MacrobenchmarkScope.openLibrary() {
    val strings = AppStrings()
    device.findObject(By.text(strings["nav_libraries"])).click()
    val library = By.text(Stack.LIBRARY)
    check(device.wait(Until.hasObject(library), NETWORK_TIMEOUT_MS)) { "Libraries never listed ${Stack.LIBRARY}" }
    device.findObject(library).click()
    check(device.wait(Until.hasObject(catalogueCard()), NETWORK_TIMEOUT_MS)) {
        "${Stack.LIBRARY} drew none of the catalogue's posters"
    }
}

/**
 * Fling the library's grid to its end and back: what [openLibrary] opened,
 * and what `FrameTimingMetric` times. Every fling waits for the grid to come
 * to rest, so each frame measured is one a viewer would have seen.
 */
public fun MacrobenchmarkScope.scrollLibraryGrid() {
    val grid = libraryGrid()
    // Away from the edges, where a fling would open the navigation drawer or
    // go back instead of scrolling.
    grid.setGestureMarginPercentage(GESTURE_MARGIN)
    repeat(FLINGS) {
        grid.fling(Direction.DOWN)
        device.waitForIdle()
    }
    repeat(FLINGS) {
        grid.fling(Direction.UP)
        device.waitForIdle()
    }
}

/** The scrollable that holds the catalogue's posters, not the navigation's. */
private fun MacrobenchmarkScope.libraryGrid(): UiObject2 =
    checkNotNull(
        device
            .findObjects(By.scrollable(true).pkg(TARGET_PACKAGE))
            .firstOrNull { it.hasObject(catalogueCard()) },
    ) { "no scrollable on screen holds the catalogue" }

/** A poster card, whose description leads with its title. */
private fun catalogueCard(): BySelector = By.descStartsWith(Stack.CATALOGUE_TITLE_PREFIX)

/** Whether any of [selectors] is on screen; UiAutomator has no "any of" selector. */
private fun anyOf(vararg selectors: BySelector): Condition<UiDevice, Boolean> =
    Condition { device -> selectors.any { device.hasObject(it) } }

/**
 * The app's own strings, read from its resources -- the test APK has no `R`
 * of the app's -- so a reworded button changes what is looked for rather
 * than breaking the journeys.
 */
private class AppStrings {
    private val resources: Resources =
        InstrumentationRegistry
            .getInstrumentation()
            .context.packageManager
            .getResourcesForApplication(TARGET_PACKAGE)

    // By name, because the ids are the app's and not this APK's. Release
    // builds keep resource names (no resource obfuscation is configured).
    @SuppressLint("DiscouragedApi")
    operator fun get(name: String): String {
        val id = resources.getIdentifier(name, "string", TARGET_PACKAGE)
        check(id != 0) { "$TARGET_PACKAGE has no string resource $name" }
        return resources.getString(id)
    }
}

/** Dex's user codes: two groups of four, as `ABCD-EFGH`. */
private val USER_CODE: Pattern = Pattern.compile("[A-Z0-9]{4}-[A-Z0-9]{4}")

/** A screen with nothing to fetch draws well inside this. */
private const val UI_TIMEOUT_MS: Long = 15_000

/** A screen waiting on the server or Dex, on a slow emulator. */
private const val NETWORK_TIMEOUT_MS: Long = 90_000

/** Connect, trust, the code's way in, the code -- with room for a retry of each. */
private const val MAX_SIGN_IN_STEPS: Int = 8

/** Enough flings to cross the catalogue the script renders, on a phone. */
private const val FLINGS: Int = 3

/** The share of the grid's width and height kept clear of a fling. */
private const val GESTURE_MARGIN: Float = 0.2f
