package dev.beam.android.lint

import com.android.tools.lint.client.api.UElementHandler
import com.android.tools.lint.detector.api.Category
import com.android.tools.lint.detector.api.Detector
import com.android.tools.lint.detector.api.Implementation
import com.android.tools.lint.detector.api.Issue
import com.android.tools.lint.detector.api.JavaContext
import com.android.tools.lint.detector.api.Scope
import com.android.tools.lint.detector.api.Severity
import com.android.tools.lint.detector.api.SourceCodeScanner
import com.intellij.psi.PsiClassOwner
import com.intellij.psi.PsiElement
import org.jetbrains.uast.UCallExpression
import org.jetbrains.uast.UElement
import org.jetbrains.uast.USimpleNameReferenceExpression

/**
 * A colour or a text size written into a screen instead of taken from the
 * design system.
 *
 * `core/designsystem` is where Beam's colours and type scale are defined --
 * the Material 3 colour schemes, the type scale and the few tokens with no
 * Material role (`BeamVideoColors`, `BeamTextStyles`). A screen that names
 * `Color(0xFF...)`, `Color.White` or `14.sp` itself sidesteps all of it: the
 * colour does not follow the theme or dynamic colour, and the size does not
 * follow the type scale, so the screen drifts from every other one.
 *
 * Two rules, both reported in Beam's own code (`dev.beam.*`) outside the
 * design system's package:
 * - [COLOR]: a `Color(...)` constructor call, or a named colour constant
 *   (`Color.Black`, `Color.Red`, ...). `Color.Transparent` and
 *   `Color.Unspecified` are not colours a person sees, and stay allowed.
 * - [TEXT_SIZE]: a text unit made from a literal, `.sp` or `.em`.
 */
public class HardcodedDesignValueDetector :
    Detector(),
    SourceCodeScanner {
    override fun getApplicableUastTypes(): List<Class<out UElement>> =
        listOf(UCallExpression::class.java, USimpleNameReferenceExpression::class.java)

    override fun createUastHandler(context: JavaContext): UElementHandler? {
        val filePackage = context.uastFile?.packageName ?: return null
        if (!filePackage.startsWith(BEAM_PACKAGE) || filePackage.startsWith(DESIGN_SYSTEM_PACKAGE)) return null
        return object : UElementHandler() {
            override fun visitCallExpression(node: UCallExpression) {
                if (node.methodName != "Color") return
                if (node.resolve()?.packageName() != GRAPHICS_PACKAGE) return
                context.report(
                    COLOR,
                    node,
                    context.getLocation(node),
                    "Hardcoded colour: use a `MaterialTheme.colorScheme` role or a `core/designsystem` token",
                )
            }

            override fun visitSimpleNameReferenceExpression(node: USimpleNameReferenceExpression) {
                when (val name = node.identifier) {
                    in NAMED_COLORS -> {
                        if (node.resolve()?.packageName() != GRAPHICS_PACKAGE) return
                        context.report(
                            COLOR,
                            node,
                            context.getLocation(node),
                            "Hardcoded colour `Color.$name`: use a `MaterialTheme.colorScheme` role " +
                                "or a `core/designsystem` token",
                        )
                    }

                    in TEXT_UNITS -> {
                        if (node.resolve()?.packageName() != UNIT_PACKAGE) return
                        context.report(
                            TEXT_SIZE,
                            node,
                            context.getLocation(node),
                            "Hardcoded text size: use a `MaterialTheme.typography` style or `BeamTextStyles`",
                        )
                    }
                }
            }
        }
    }

    public companion object {
        private const val BEAM_PACKAGE = "dev.beam."
        private const val DESIGN_SYSTEM_PACKAGE = "dev.beam.android.core.designsystem"
        private const val GRAPHICS_PACKAGE = "androidx.compose.ui.graphics"
        private const val UNIT_PACKAGE = "androidx.compose.ui.unit"

        /** `Color.Companion`'s constants, less the two that are not a visible colour. */
        private val NAMED_COLORS =
            setOf(
                "Black",
                "DarkGray",
                "Gray",
                "LightGray",
                "White",
                "Red",
                "Green",
                "Blue",
                "Yellow",
                "Cyan",
                "Magenta",
            )

        private val TEXT_UNITS = setOf("sp", "em")

        private val IMPLEMENTATION =
            Implementation(HardcodedDesignValueDetector::class.java, Scope.JAVA_FILE_SCOPE)

        @JvmField
        public val COLOR: Issue =
            Issue.create(
                id = "HardcodedColor",
                briefDescription = "Hardcoded colour outside the design system",
                explanation =
                    """
                    Colours come from the theme: a `MaterialTheme.colorScheme` role, which \
                    follows light and dark mode and the wallpaper's dynamic colour, or a \
                    token in `core/designsystem` for the rare colour with no Material role. \
                    A literal colour in a screen does neither.
                    """,
                category = Category.CORRECTNESS,
                priority = 5,
                severity = Severity.ERROR,
                implementation = IMPLEMENTATION,
            )

        @JvmField
        public val TEXT_SIZE: Issue =
            Issue.create(
                id = "HardcodedTextSize",
                briefDescription = "Hardcoded text size outside the design system",
                explanation =
                    """
                    Text sizes come from the type scale: a `MaterialTheme.typography` \
                    style, or a `BeamTextStyles` style derived from one. A literal `.sp` \
                    in a screen drifts from the scale every other screen uses.
                    """,
                category = Category.CORRECTNESS,
                priority = 5,
                severity = Severity.ERROR,
                implementation = IMPLEMENTATION,
            )

        private fun PsiElement.packageName(): String? = (containingFile as? PsiClassOwner)?.packageName
    }
}
