package dev.beam.android.baselineprofile

import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.beam.android.benchmark.journeys.TARGET_PACKAGE
import dev.beam.android.benchmark.journeys.openLibrary
import dev.beam.android.benchmark.journeys.scrollLibraryGrid
import dev.beam.android.benchmark.journeys.signedIn
import dev.beam.android.benchmark.journeys.startToFirstScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The journeys whose code the release build compiles ahead of time: the
 * classes and methods each one runs land in the profile, so a viewer's first
 * start and first scroll run compiled code rather than the interpreter's.
 *
 * Each is the journey `:benchmark` times, from `:benchmark:journeys`, so the
 * profile covers exactly what is measured. Run by
 * `mise run android:baselineprofile`, against the stack it starts.
 */
@RunWith(AndroidJUnit4::class)
class BaselineProfileGenerator {
    @get:Rule
    val rule = BaselineProfileRule()

    /** A cold start to the first screen: Hilt, the core, the theme, sign-in. */
    @Test
    fun startup() =
        rule.collect(packageName = TARGET_PACKAGE) {
            startToFirstScreen()
        }

    /** Signed in, Libraries, a library's grid, scrolled to its end and back. */
    @Test
    fun browse() =
        rule.collect(packageName = TARGET_PACKAGE) {
            startToFirstScreen()
            signedIn()
            openLibrary()
            scrollLibraryGrid()
        }
}
