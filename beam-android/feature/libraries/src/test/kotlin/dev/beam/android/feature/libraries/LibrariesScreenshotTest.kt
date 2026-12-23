package dev.beam.android.feature.libraries

import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.offlineFailure
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import uniffi.beam_client_core.LibrarySummary

/** The libraries list, in every state, across the screenshot matrix (#532). */
@RunWith(ParameterizedRobolectricTestRunner::class)
class LibrariesScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("libraries", case) { state ->
            LibrariesScreen(state = librariesIn(state), onOpenLibrary = {}, onRetry = {})
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> = ScreenshotMatrix.cases(store = true)
    }
}

/** The libraries list in [state], built from the shared fixtures. */
internal fun librariesIn(state: ScreenState): LoadState<List<LibrarySummary>> =
    when (state) {
        ScreenState.Loading -> {
            LoadState.Loading()
        }

        ScreenState.Empty -> {
            LoadState.Success(emptyList())
        }

        ScreenState.Error -> {
            val failure = offlineFailure()
            LoadState.Failure(failure.message, failure.retryable)
        }

        ScreenState.Content -> {
            LoadState.Success(
                listOf(
                    Fixtures.library(),
                    Fixtures.library(id = "library-2", name = "Series", size = 0u),
                    Fixtures.library(id = "library-3", name = "Documentaries", scanRunning = true),
                ),
            )
        }
    }
