package dev.beam.android.lint

import com.android.tools.lint.checks.infrastructure.LintDetectorTest
import com.android.tools.lint.checks.infrastructure.TestFile
import com.android.tools.lint.detector.api.Detector
import com.android.tools.lint.detector.api.Issue

/**
 * The rule that keeps a reintroduced literal out of the UI: each case is a
 * small source file lint actually analyses, against stubs of the Compose
 * declarations the rule keys on.
 */
class ComposeHardcodedTextDetectorTest : LintDetectorTest() {
    override fun getDetector(): Detector = ComposeHardcodedTextDetector()

    override fun getIssues(): List<Issue> = listOf(ComposeHardcodedTextDetector.ISSUE)

    fun `test a literal passed to Text is an error`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.example

                    import androidx.compose.material3.Text
                    import androidx.compose.runtime.Composable

                    @Composable
                    fun Greeting() {
                        Text("Play")
                    }
                    """,
                ).indented(),
            ).run()
            .expectErrorCount(1)
            .expectContains("Hardcoded text passed to Text's text")
    }

    fun `test a template with words in it is an error, by name or position`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.example

                    import androidx.compose.material3.Text
                    import androidx.compose.runtime.Composable

                    @Composable
                    fun Remaining(minutes: Int) {
                        Text(text = "${'$'}{minutes}m left")
                        EmptyState(title = "Nothing here", description = "Add a library")
                    }

                    @Composable
                    fun EmptyState(title: String, description: String) {}
                    """,
                ).indented(),
            ).run()
            .expectErrorCount(3)
    }

    fun `test resources, variables, punctuation and debug labels are clean`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.example

                    import androidx.compose.material3.Text
                    import androidx.compose.runtime.Composable
                    import androidx.compose.ui.res.stringResource

                    @Composable
                    fun Clean(title: String, count: Int) {
                        Text(stringResource(1))
                        Text(title)
                        Text("·")
                        Text("${'$'}count / ${'$'}count")
                        animate(label = "shimmerProgress")
                    }

                    @Composable
                    fun animate(label: String) {}

                    // Not a composable: a log line or an exception message is
                    // not UI copy.
                    fun log(text: String) {}

                    fun notUi() {
                        log(text = "loaded the library")
                    }
                    """,
                ).indented(),
            ).run()
            .expectClean()
    }

    private companion object {
        val STUBS: Array<TestFile> =
            arrayOf(
                kotlin(
                    """
                    package androidx.compose.runtime

                    annotation class Composable
                    """,
                ).indented(),
                kotlin(
                    """
                    package androidx.compose.material3

                    import androidx.compose.runtime.Composable

                    @Composable
                    fun Text(text: String, maxLines: Int = 1) {}
                    """,
                ).indented(),
                kotlin(
                    """
                    package androidx.compose.ui.res

                    import androidx.compose.runtime.Composable

                    @Composable
                    fun stringResource(id: Int): String = ""
                    """,
                ).indented(),
            )
    }
}
