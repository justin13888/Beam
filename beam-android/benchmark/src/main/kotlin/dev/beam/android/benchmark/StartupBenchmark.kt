package dev.beam.android.benchmark

import androidx.benchmark.macro.BaselineProfileMode
import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.StartupMode
import androidx.benchmark.macro.StartupTimingMetric
import androidx.benchmark.macro.junit4.MacrobenchmarkRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.beam.android.benchmark.journeys.TARGET_PACKAGE
import dev.beam.android.benchmark.journeys.startToFirstScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Cold start to the first frame, as a viewer meets it after a reboot or once
 * the system has reclaimed the app: the process, Hilt, the core and the first
 * screen, every iteration from nothing.
 *
 * Measured twice. With the baseline profile is what a viewer installing from
 * Play gets, and what NFR-309 budgets; `Require` fails the run outright when
 * the build carries no profile, rather than quietly timing the interpreter.
 * With no compilation at all is the comparison that shows what the profile
 * buys.
 */
@RunWith(AndroidJUnit4::class)
class StartupBenchmark {
    @get:Rule
    val rule = MacrobenchmarkRule()

    @Test
    fun coldStartBaselineProfile() = coldStart(CompilationMode.Partial(BaselineProfileMode.Require))

    @Test
    fun coldStartNoCompilation() = coldStart(CompilationMode.None())

    private fun coldStart(compilation: CompilationMode) =
        rule.measureRepeated(
            packageName = TARGET_PACKAGE,
            metrics = listOf(StartupTimingMetric()),
            compilationMode = compilation,
            startupMode = StartupMode.COLD,
            iterations = ITERATIONS,
            setupBlock = { pressHome() },
        ) {
            startToFirstScreen()
        }

    private companion object {
        /** Enough for a stable median on an emulator, as AndroidX's samples use. */
        const val ITERATIONS = 10
    }
}
