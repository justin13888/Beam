package dev.beam.android.core.testing

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Context
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityManager
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.FontScale
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeContentTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.test.core.app.ApplicationProvider
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import coil3.serviceLoaderEnabled
import com.github.takahirom.roborazzi.RoborazziATFAccessibilityCheckOptions
import com.github.takahirom.roborazzi.RoborazziATFAccessibilityChecker
import com.github.takahirom.roborazzi.checkRoboAccessibility
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckPreset
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResultUtils
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityViewCheckResult
import com.google.android.apps.common.testing.accessibility.framework.checks.TextContrastCheck
import com.google.android.apps.common.testing.accessibility.framework.uielement.ViewHierarchyElement
import dev.beam.android.core.designsystem.BeamTheme
import org.hamcrest.CoreMatchers.allOf
import org.hamcrest.Description
import org.hamcrest.Matcher
import org.hamcrest.TypeSafeMatcher
import org.junit.Assert.assertTrue
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import kotlin.coroutines.EmptyCoroutineContext

/**
 * The largest font scale Android offers, and the one every screen is checked at.
 *
 * Every screen test puts its screen through the same checks (#531).
 *
 * A screen test renders one of a feature's stateless screens with fixture
 * state through [setScreen], then calls [assertAccessible]. That runs Google's
 * Accessibility Test Framework over the rendered tree -- unlabelled controls,
 * touch targets under 48dp, text and image contrast, duplicate or redundant
 * descriptions, traversal-order cycles -- and fails the test on any warning as
 * well as any error, so a regression is a red build rather than a log line
 * nobody reads.
 *
 * ATF cannot see clipped text in Compose, which is the failure a font scale of
 * 2.0 actually produces, so [assertAccessible] checks that as well: a text that
 * overflows the space it was given must say so with an ellipsis rather than
 * being cut off mid-glyph.
 */
public const val LargestFontScale: Float = 2.0f

/**
 * Replaces the app's image loader with one that has no fetchers, so every
 * image fails at once and shows its placeholder.
 *
 * At once, on the thread that asked, rather than on the IO threads Coil uses
 * by default. Compose's idle wait does not wait for those, so on a busy host a
 * screen was sometimes drawn while its artwork was still loading: a shimmer in
 * place of the icon, and a screenshot that did not match its reference.
 */
@OptIn(DelicateCoilApi::class)
public fun refuseArtwork() {
    SingletonImageLoader.setUnsafe(
        ImageLoader
            .Builder(ApplicationProvider.getApplicationContext())
            .serviceLoaderEnabled(false)
            .interceptorCoroutineContext(EmptyCoroutineContext)
            .fetcherCoroutineContext(EmptyCoroutineContext)
            .build(),
    )
}

/**
 * Sets the device up for [assertAccessible], for a test that launches an
 * activity rather than rendering a screen with [setScreen]: artwork that never
 * loads, a screen reader running, and the device's own font scale at
 * [fontScale].
 */
public fun prepareDevice(fontScale: Float = 1f) {
    refuseArtwork()
    turnOnScreenReader()
    // The override in setScreen reaches only the screen's own window. A dialog
    // or a bottom sheet is a window of its own, which takes its density from
    // the device configuration, so the device is set to the same font scale.
    RuntimeEnvironment.setFontScale(fontScale)
}

/**
 * Renders [content] as a screen: in Beam's own light or dark scheme, on a
 * surface, at [fontScale].
 *
 * Dynamic colour is off, as in the design system's screenshots: it derives the
 * palette from a wallpaper Robolectric does not have, which would make both the
 * contrast checks and the references depend on the host rather than the code.
 * Artwork never loads: the image loader has no fetchers, so every poster shows
 * its placeholder at once, which is what a screen looks like offline and is the
 * same on every host.
 */
public fun ComposeContentTestRule.setScreen(
    fontScale: Float = 1f,
    darkTheme: Boolean = false,
    content: @Composable () -> Unit,
) {
    prepareDevice(fontScale)
    setContent {
        DeviceConfigurationOverride(DeviceConfigurationOverride.FontScale(fontScale)) {
            BeamTheme(darkTheme = darkTheme, dynamicColor = false) {
                Surface { content() }
            }
        }
    }
}

/**
 * Fails if the rendered screen has any accessibility finding.
 *
 * Every root is checked, not only the screen's own: a dialog or a bottom sheet
 * is a window of its own, and is exactly where an unlabelled close button
 * hides.
 */
public fun ComposeTestRule.assertAccessible() {
    waitForIdle()
    val roots = onAllNodes(isRoot())
    val options =
        RoborazziATFAccessibilityCheckOptions(
            checker =
                RoborazziATFAccessibilityChecker(
                    preset = AccessibilityCheckPreset.LATEST,
                    suppressions = disabledTextContrast,
                ),
            failureLevel = RoborazziATFAccessibilityChecker.CheckLevel.Warning,
        )
    repeat(roots.fetchSemanticsNodes().size) { index ->
        roots[index].checkRoboAccessibility(roborazziATFAccessibilityCheckOptions = options)
    }
    assertNoClippedText()
}

/**
 * The one finding the checks set aside: the contrast of a disabled control's
 * text. A disabled control is drawn faded on purpose, and WCAG 1.4.3 exempts
 * inactive components; everything else, enabled or not, is still checked.
 */
private val disabledTextContrast: Matcher<AccessibilityViewCheckResult> =
    allOf<AccessibilityViewCheckResult>(
        AccessibilityCheckResultUtils.matchesCheck(TextContrastCheck::class.java),
        AccessibilityCheckResultUtils.matchesElements(
            object : TypeSafeMatcher<ViewHierarchyElement>() {
                // The text is a node of its own inside the control, and it is
                // the control that is disabled.
                override fun matchesSafely(element: ViewHierarchyElement): Boolean =
                    generateSequence(element) { it.parentView }.any { !it.isEnabled }

                override fun describeTo(description: Description) {
                    description.appendText("an element inside a disabled control")
                }
            },
        ),
    )

/**
 * Fails if any text is cut off: it is taller than the space it was given, or
 * runs past its line limit, without ending in an ellipsis.
 *
 * A title limited to one line and ellipsized is a design decision; a label in a
 * fixed-height box that grows past it at a large font scale is a defect, and
 * the only way to tell them apart from the outside is whether the overflow is
 * marked.
 *
 * Height only: the layout a text reports through its semantics is measured at
 * the widest it was allowed rather than at its own width, so its horizontal
 * overflow is reported for every text narrower than its container and says
 * nothing.
 */
public fun ComposeTestRule.assertNoClippedText() {
    val texts =
        onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult), useUnmergedTree = true)
            .fetchSemanticsNodes()
    val clipped = texts.mapNotNull { it.clipping() }
    assertTrue("text cut off rather than ellipsized: $clipped", clipped.isEmpty())
}

private fun SemanticsNode.clipping(): String? {
    val layouts = mutableListOf<TextLayoutResult>()
    config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
    val layout = layouts.firstOrNull() ?: return null
    if (!layout.didOverflowHeight) return null
    val lastLine = layout.lineCount - 1
    if (lastLine >= 0 && layout.isLineEllipsized(lastLine)) return null
    return describe()
}

private fun SemanticsNode.describe(): String =
    config
        .getOrNull(SemanticsProperties.Text)
        ?.joinToString(" ") { it.text }
        ?: "node $id"

/**
 * What a screen reader reads, in the order it moves through the screen: each
 * focusable element's spoken label, as TalkBack is handed them.
 *
 * The order is the one Compose gives the platform, as each element's
 * "traverse before" link, so it reflects traversal groups and indices and the
 * geometry they override, not the order the elements were composed in. Only
 * the screen's own window is read; a dialog over it has an order of its own.
 */
public fun ComposeContentTestRule.screenReaderOrder(): List<String> {
    waitForIdle()
    val view = composeView()
    val provider = checkNotNull(view.accessibilityNodeProvider) { "the screen exposes no accessibility nodes" }
    val labels =
        onAllNodes(SemanticsMatcher("any node") { true })
            .fetchSemanticsNodes()
            .associate { it.id to it.spokenLabel() }
    val next =
        onAllNodes(SemanticsMatcher("any node") { true }, useUnmergedTree = true)
            .fetchSemanticsNodes()
            .map { it.id }
            .mapNotNull { id ->
                val info = provider.createAccessibilityNodeInfo(id) ?: return@mapNotNull null
                val before = info.extras.getInt(TRAVERSAL_BEFORE, NO_NODE)
                (id to before).takeIf { before != NO_NODE }
            }.toMap()
    check(next.isNotEmpty()) { "Compose gave no traversal order: is a screen reader on?" }
    val first = next.keys.single { it !in next.values }
    return generateSequence(first) { next[it] }
        .mapNotNull { labels[it] }
        .filter { it.isNotBlank() }
        .toList()
}

private fun SemanticsNode.spokenLabel(): String {
    val description = config.getOrNull(SemanticsProperties.ContentDescription).orEmpty()
    val text = config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
    return (description.ifEmpty { text }).joinToString(" ")
}

private fun ComposeContentTestRule.composeView(): View {
    val activity = (this as AndroidComposeTestRule<*, *>).activity
    return checkNotNull(activity.window.decorView.findComposeView()) { "no Compose view on screen" }
}

// The Compose view is the one that serves its own accessibility nodes; no
// other view on a Compose screen has a node provider.
private fun View.findComposeView(): View? =
    when {
        accessibilityNodeProvider != null -> this
        this is ViewGroup -> (0 until childCount).firstNotNullOfOrNull { getChildAt(it).findComposeView() }
        else -> null
    }

/**
 * Turns on what Compose reads as a screen reader running: accessibility with
 * touch exploration and an enabled service. Compose computes the traversal
 * order it hands the platform only while one is, so without this the
 * accessibility checks would never see that order and [screenReaderOrder]
 * would have none to read.
 */
private fun turnOnScreenReader() {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val manager = Shadows.shadowOf(context.getSystemService(AccessibilityManager::class.java))
    manager.setEnabled(true)
    manager.setTouchExplorationEnabled(true)
    manager.setEnabledAccessibilityServiceList(listOf(AccessibilityServiceInfo()))
}

/** The extra Compose sets on each node for tests, naming the node read after it. */
private const val TRAVERSAL_BEFORE = "android.view.accessibility.extra.EXTRA_DATA_TEST_TRAVERSALBEFORE_VAL"
private const val NO_NODE = Int.MIN_VALUE
