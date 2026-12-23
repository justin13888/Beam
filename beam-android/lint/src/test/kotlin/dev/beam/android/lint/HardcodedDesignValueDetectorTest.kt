package dev.beam.android.lint

import com.android.tools.lint.checks.infrastructure.LintDetectorTest
import com.android.tools.lint.checks.infrastructure.TestFile
import com.android.tools.lint.detector.api.Detector
import com.android.tools.lint.detector.api.Issue

/**
 * The rule that keeps colours and text sizes in the design system: each case
 * is a small source file lint analyses, against stubs of the Compose
 * declarations the rule resolves to.
 */
class HardcodedDesignValueDetectorTest : LintDetectorTest() {
    override fun getDetector(): Detector = HardcodedDesignValueDetector()

    override fun getIssues(): List<Issue> =
        listOf(HardcodedDesignValueDetector.COLOR, HardcodedDesignValueDetector.TEXT_SIZE)

    fun `test a colour literal and a named colour in a screen are errors`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.android.feature.player

                    import androidx.compose.ui.graphics.Color

                    val backdrop = Color(0xFF000000)
                    val controls = Color.White
                    """,
                ).indented(),
            ).run()
            .expectErrorCount(2)
            .expectContains("Hardcoded colour Color.White")
    }

    fun `test a platform colour constant or factory in a screen is an error`() {
        lint()
            .files(
                kotlin(
                    """
                    package dev.beam.android.feature.player

                    import android.graphics.Color

                    val shutter = Color.BLACK
                    val accent = Color.rgb(0, 104, 120)
                    val named = Color.parseColor("#006878")
                    val none = Color.TRANSPARENT
                    """,
                ).indented(),
            ).run()
            .expectErrorCount(3)
            .expectContains("Hardcoded colour Color.BLACK")
    }

    fun `test a literal text size in a screen is an error`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.android.feature.home

                    import androidx.compose.ui.unit.em
                    import androidx.compose.ui.unit.sp

                    val title = 22.sp
                    val tracking = 0.1.em
                    """,
                ).indented(),
            ).run()
            .expectErrorCount(2)
            .expectContains("Hardcoded text size")
    }

    fun `test the design system itself, transparency and same-named declarations are clean`() {
        lint()
            .files(
                *STUBS,
                kotlin(
                    """
                    package dev.beam.android.core.designsystem

                    import androidx.compose.ui.graphics.Color
                    import androidx.compose.ui.unit.sp

                    val brand = Color(0xFF006878)
                    val onVideo = Color.White
                    val badge = 11.sp
                    """,
                ).indented(),
                kotlin(
                    """
                    package dev.beam.android.feature.player

                    import androidx.compose.ui.graphics.Color

                    // Not a colour anyone sees.
                    val none = Color.Transparent
                    val unset = Color.Unspecified

                    // Not Compose's: a name that merely matches is not reported.
                    object Palette {
                        val White = 1
                    }

                    fun Color(name: String): String = name

                    val label = Color("red")
                    val white = Palette.White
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
                    package androidx.compose.ui.graphics

                    class Color(val value: ULong) {
                        companion object {
                            val Black = Color(0xFF000000)
                            val White = Color(0xFFFFFFFF)
                            val Transparent = Color(0)
                            val Unspecified = Color(0)
                        }
                    }

                    fun Color(color: Long): Color = Color(color.toULong())
                    """,
                ).indented(),
                kotlin(
                    """
                    package androidx.compose.ui.unit

                    class TextUnit(val value: Float)

                    val Int.sp: TextUnit get() = TextUnit(toFloat())
                    val Double.sp: TextUnit get() = TextUnit(toFloat())
                    val Double.em: TextUnit get() = TextUnit(toFloat())
                    """,
                ).indented(),
            )
    }
}
