package dev.beam.android.benchmark

import androidx.benchmark.macro.BaselineProfileMode
import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.FrameTimingMetric
import androidx.benchmark.macro.junit4.MacrobenchmarkRule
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
 * The library grid's frames while a viewer flings through it: posters
 * composed, laid out and loaded as they scroll in. Only the flings are timed;
 * signing in and opening the library are each iteration's setup.
 *
 * With the baseline profile, as Play installs the app, and `Require`d, so a
 * build without one fails the run rather than timing the interpreter.
 */
@RunWith(AndroidJUnit4::class)
class ScrollBenchmark {
    @get:Rule
    val rule = MacrobenchmarkRule()

    @Test
    fun scrollLibraryGridBaselineProfile() =
        rule.measureRepeated(
            packageName = TARGET_PACKAGE,
            metrics = listOf(FrameTimingMetric()),
            compilationMode = CompilationMode.Partial(BaselineProfileMode.Require),
            iterations = ITERATIONS,
            setupBlock = {
                startToFirstScreen()
                signedIn()
                openLibrary()
            },
        ) {
            scrollLibraryGrid()
        }

    private companion object {
        /** Each iteration flings the whole grid, so a few give hundreds of frames. */
        const val ITERATIONS = 5
    }
}
