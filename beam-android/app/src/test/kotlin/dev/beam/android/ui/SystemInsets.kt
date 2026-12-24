package dev.beam.android.ui

import android.graphics.Rect
import android.view.View
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsCompat.Type
import androidx.test.core.app.ActivityScenario
import dev.beam.android.MainActivity
import kotlin.math.roundToInt

/** What the system bars take from each end of a window in these suites, in dp and, at `mdpi`, pixels. */
internal const val STATUS_BAR = 48
internal const val NAVIGATION_BAR = 48
private const val KEYBOARD = 200

internal val SYSTEM_BARS: WindowInsetsCompat =
    insets(statusBar = Insets.of(0, STATUS_BAR, 0, 0), navigationBar = Insets.of(0, 0, 0, NAVIGATION_BAR))

/** [SYSTEM_BARS] with the keyboard up. It is measured from the window's edge, so it covers the navigation bar too. */
internal val SYSTEM_BARS_AND_KEYBOARD: WindowInsetsCompat =
    insets(
        statusBar = Insets.of(0, STATUS_BAR, 0, 0),
        navigationBar = Insets.of(0, 0, 0, NAVIGATION_BAR),
        keyboard = Insets.of(0, 0, 0, KEYBOARD),
    )

internal fun insets(
    statusBar: Insets = Insets.NONE,
    navigationBar: Insets = Insets.NONE,
    cutout: Insets = Insets.NONE,
    keyboard: Insets = Insets.NONE,
): WindowInsetsCompat =
    WindowInsetsCompat
        .Builder()
        .setInsets(Type.statusBars(), statusBar)
        .setInsets(Type.navigationBars(), navigationBar)
        .setInsets(Type.displayCutout(), cutout)
        .setInsets(Type.ime(), keyboard)
        .build()

/** Sends the activity [insets], as a device would. */
internal fun ActivityScenario<MainActivity>.dispatch(insets: WindowInsetsCompat) {
    onActivity { ViewCompat.dispatchApplyWindowInsets(it.window.decorView, insets) }
}

internal fun ActivityScenario<MainActivity>.windowBounds(): Rect = boundsOf { it }

internal fun ActivityScenario<MainActivity>.boundsOf(find: (View) -> View): Rect {
    val bounds = Rect()
    onActivity { activity ->
        val view = find(activity.window.decorView)
        val (left, top) = IntArray(2).also(view::getLocationInWindow)
        bounds.set(left, top, left + view.width, top + view.height)
    }
    return bounds
}

internal fun SemanticsNodeInteraction.bounds(): Rect =
    fetchSemanticsNode().boundsInWindow.run {
        Rect(left.roundToInt(), top.roundToInt(), right.roundToInt(), bottom.roundToInt())
    }
