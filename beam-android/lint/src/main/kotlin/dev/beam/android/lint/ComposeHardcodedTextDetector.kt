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
import com.intellij.psi.PsiMethod
import org.jetbrains.uast.UCallExpression
import org.jetbrains.uast.UElement
import org.jetbrains.uast.UExpression
import org.jetbrains.uast.ULiteralExpression
import org.jetbrains.uast.UPolyadicExpression
import org.jetbrains.uast.skipParenthesizedExprDown

/**
 * A string literal handed straight to a composable as text a person reads.
 *
 * Android Lint's own `HardcodedText` and `SetTextI18n` see only XML layouts
 * and `TextView.setText`, so in a Compose app they find nothing: `Text("Play")`
 * passes both. This is the same rule for composables. It reports a literal --
 * or a string template with literal words in it, like `"${n}m left"` -- passed
 * to a parameter that names what is shown or spoken (`text`, `title`,
 * `contentDescription`, ...) of any `@Composable` function, Beam's own
 * included.
 *
 * Deliberately not reported: a literal with no letters in it (`"·"`, `""`), a
 * parameter outside [TEXT_PARAMETERS] -- notably `label`, which on the
 * animation APIs is a debugging name and never shown -- and anything that is
 * not a direct argument, because a string that reaches a composable through a
 * variable is the variable's author's to resolve, and chasing it would report
 * names and server-provided text that are not UI copy at all.
 */
public class ComposeHardcodedTextDetector :
    Detector(),
    SourceCodeScanner {
    override fun getApplicableUastTypes(): List<Class<out UElement>> = listOf(UCallExpression::class.java)

    override fun createUastHandler(context: JavaContext): UElementHandler =
        object : UElementHandler() {
            override fun visitCallExpression(node: UCallExpression) {
                val method = node.resolve() ?: return
                if (!method.isComposable()) return
                val arguments = context.evaluator.computeArgumentMapping(node, method)
                for ((argument, parameter) in arguments) {
                    if (parameter.name !in TEXT_PARAMETERS) continue
                    if (!argument.isHardcodedText()) continue
                    context.report(
                        ISSUE,
                        argument,
                        context.getLocation(argument),
                        // The name as written: a composable with an inline-class
                        // parameter is compiled under a mangled name (`Text-Nvy7gAk`).
                        "Hardcoded text passed to `${node.methodName ?: method.name}`'s `${parameter.name}`: " +
                            "use `stringResource` (or `pluralStringResource`) instead",
                    )
                }
            }
        }

    public companion object {
        private const val COMPOSABLE = "androidx.compose.runtime.Composable"

        /**
         * The parameter names that carry text a person reads or hears, across
         * Material 3, Glance, and Beam's own components.
         */
        private val TEXT_PARAMETERS =
            setOf(
                "text",
                "title",
                "subtitle",
                "headline",
                "description",
                "contentDescription",
                "message",
                "actionLabel",
                "placeholder",
                "supportingText",
                "confirmLabel",
                "dismissLabel",
            )

        @JvmField
        public val ISSUE: Issue =
            Issue.create(
                id = "ComposeHardcodedText",
                briefDescription = "Hardcoded text in a composable",
                explanation =
                    """
                    Text a person reads or hears belongs in a string resource, so it \
                    can be translated and so pseudo-locale builds can exercise it. A \
                    literal passed to a composable is frozen in English. Use \
                    `stringResource` or `pluralStringResource` in the composable, or \
                    hand it a `UiText` from the view model.
                    """,
                category = Category.I18N,
                priority = 5,
                severity = Severity.ERROR,
                implementation =
                    Implementation(
                        ComposeHardcodedTextDetector::class.java,
                        Scope.JAVA_FILE_SCOPE,
                    ),
            )

        private fun PsiMethod.isComposable(): Boolean = annotations.any { it.qualifiedName == COMPOSABLE }

        private fun UExpression.isHardcodedText(): Boolean =
            when (val expression = skipParenthesizedExprDown()) {
                is ULiteralExpression -> (expression.value as? String)?.hasWords() == true

                // A string template is a polyadic expression whose literal
                // parts are its literal operands.
                is UPolyadicExpression -> expression.operands.any { it.isHardcodedText() }

                else -> false
            }

        private fun String.hasWords(): Boolean = any { it.isLetter() }
    }
}
