package dev.beam.android.core.testing

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.ComposeContentTestRule
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.ffi.BeamFailure
import dev.beam.android.core.ffi.toFailure
import org.junit.rules.TestRule
import org.junit.runner.Description
import org.junit.runners.model.Statement
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.BeamException
import java.util.TimeZone

/**
 * The screen-level screenshot matrix (#532): every screen, in each of the
 * states it can be in, recorded as a reference `android:screenshot` verifies.
 *
 * Four axes could multiply every state -- device, theme, font scale and
 * locale -- and all of them at once would be 16 images per state, most of
 * them saying the same thing twice. The matrix is pruned instead by one rule:
 *
 * - **Every state at the baseline**: a phone, the light theme, a font scale of
 *   1.0 and a left-to-right locale. A loading, empty or error state is a
 *   design-system view the screen places; how it reacts to an axis is the
 *   design system's to show, and it shows it once there.
 * - **The content state on each axis, one at a time**: dark, tablet, the
 *   largest font scale, and the `ar-XB` right-to-left pseudo-locale. Content is
 *   where a screen's own layout lives, so it is where an axis can break
 *   something the baseline does not show -- a colour defined for one theme
 *   only, a list that does not use a wide window, a label that does not wrap,
 *   a row that does not mirror. Moving one axis at a time keeps every diff
 *   attributable to that axis.
 *
 * A screen that has no such state -- one that renders its content
 * immediately, with nothing to load -- leaves it out of [ScreenshotMatrix.cases]
 * rather than recording its content under the state's name.
 */
public enum class ScreenState(
    internal val slug: String,
) {
    Loading("loading"),
    Empty("empty"),
    Error("error"),
    Content("content"),
}

/**
 * The window a screen is drawn in.
 *
 * The matrix's own devices are mdpi, where a dp is a pixel: a one-dp change in
 * a padding is then a one-pixel change in the reference, and the images stay
 * small enough to review in a diff. A Robolectric window has no system bars,
 * so these sizes are the whole of what the screen is given.
 */
public enum class ScreenDevice(
    internal val slug: String,
    internal val size: String,
    internal val density: String = "mdpi",
) {
    /** A typical phone held upright: the compact width class. */
    Phone("phone", "w400dp-h800dp"),

    /** A tablet held sideways: the expanded width class. */
    Tablet("tablet", "w1280dp-h800dp"),

    /**
     * A phone held sideways: the medium width class over a compact height,
     * the shape a film is watched in. Not one of [ScreenshotMatrix.ContentVariants]
     * -- a browsing screen in landscape is the tablet's case squeezed -- so
     * only the screens built for landscape record it (#533).
     */
    PhoneLandscape("phone-landscape", "w800dp-h400dp"),

    /**
     * An inner foldable display, held with the fold across it: the medium
     * width class. Recorded by the screens that lay themselves out around a
     * fold, half-open in the tabletop posture (#533).
     */
    Foldable("foldable", "w700dp-h840dp"),

    /**
     * A phone at the size Play's store screenshots take: 9:16, drawn at
     * xxhdpi, so 1080 x 1920 pixels (#537).
     */
    StorePhone("store-phone", "w360dp-h640dp", "xxhdpi"),

    /**
     * A tablet at the size Play's 10-inch store screenshots take: 16:9 with
     * both sides at least 1080 pixels, drawn at xhdpi, so 2560 x 1440 (#537).
     */
    StoreTablet("store-tablet", "w1280dp-h720dp", "xhdpi"),
}

/**
 * One point in the matrix: where, in which theme, at which font scale and in
 * which locale a screen is drawn.
 *
 * @property rtlPseudoLocale whether the screen is drawn under `ar-XB`, the
 *   pseudo-locale the debug build generates from the English resources (#529):
 *   every string mirrored and the layout right to left.
 */
public data class ScreenVariant(
    val device: ScreenDevice = ScreenDevice.Phone,
    val darkTheme: Boolean = false,
    val fontScale: Float = 1f,
    val rtlPseudoLocale: Boolean = false,
) {
    /** The Robolectric qualifiers that put the device in this variant. */
    internal val qualifiers: String
        get() =
            listOfNotNull(
                if (rtlPseudoLocale) RTL_PSEUDO_LOCALE else null,
                device.size,
                device.density,
            ).joinToString("-")

    /** What this variant changes from the baseline, as a file-name suffix. */
    internal val slug: String
        get() =
            listOfNotNull(
                device.slug.takeIf { device != ScreenDevice.Phone },
                "dark".takeIf { darkTheme },
                "font-scale-${fontScale.toInt()}".takeIf { fontScale != 1f },
                "rtl".takeIf { rtlPseudoLocale },
            ).joinToString("-")
}

/** A screen state drawn in one variant: one reference image. */
public data class ScreenshotCase(
    val state: ScreenState,
    val variant: ScreenVariant,
) {
    /** The reference's name within its screen, e.g. `content-dark`. */
    public val name: String
        get() = listOf(state.slug, variant.slug).filter { it.isNotEmpty() }.joinToString("-")

    // The parameterised runner names each test after its case.
    override fun toString(): String = name
}

/** The pruned matrix: the rule [ScreenState] documents. */
public object ScreenshotMatrix {
    /** A phone, light, at a font scale of 1.0, left to right. */
    public val Baseline: ScreenVariant = ScreenVariant()

    /** Each axis moved off the baseline on its own. */
    public val ContentVariants: List<ScreenVariant> =
        listOf(
            Baseline.copy(darkTheme = true),
            Baseline.copy(device = ScreenDevice.Tablet),
            Baseline.copy(fontScale = LargestFontScale),
            Baseline.copy(rtlPseudoLocale = true),
        )

    /**
     * The content state again at the sizes Play's store screenshots take, for
     * the screens the listing shows. They are references like every other, so
     * a store screenshot is always one `android:screenshot` verifies; the
     * phone and tablet ones above stay at mdpi for reviewable diffs.
     */
    public val StoreVariants: List<ScreenVariant> =
        listOf(
            Baseline.copy(device = ScreenDevice.StorePhone),
            Baseline.copy(device = ScreenDevice.StoreTablet),
        )

    /**
     * Every case a screen with [states] records: each state at the baseline,
     * and the content state in every one of [ContentVariants] as well -- and
     * in [StoreVariants] too when the screen is in the store listing
     * ([store]).
     */
    public fun cases(
        states: Set<ScreenState> = ScreenState.entries.toSet(),
        store: Boolean = false,
    ): List<ScreenshotCase> {
        val baseline = ScreenState.entries.filter { it in states }.map { ScreenshotCase(it, Baseline) }
        val hasContent = ScreenState.Content in states
        val variants = if (store) ContentVariants + StoreVariants else ContentVariants
        val content = variants.filter { hasContent }.map { ScreenshotCase(ScreenState.Content, it) }
        return baseline + content
    }
}

/**
 * Puts the device in [variant]'s window size and locale before the activity a
 * compose rule launches is created.
 *
 * Order it before the compose rule (`@get:Rule(order = 0)`): the activity takes
 * its configuration when it starts, so qualifiers set afterwards would reach
 * the application but not the screen.
 *
 * The time zone is pinned to UTC for the test as well: screens show dates in
 * the device's zone, so without it a reference recorded in one zone fails to
 * verify in another, and the host would decide whether the build is green.
 */
public class ScreenVariantRule(
    private val variant: ScreenVariant,
) : TestRule {
    override fun apply(
        base: Statement,
        description: Description,
    ): Statement =
        object : Statement() {
            override fun evaluate() {
                val zone = TimeZone.getDefault()
                TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
                try {
                    RuntimeEnvironment.setQualifiers(variant.qualifiers)
                    base.evaluate()
                } finally {
                    TimeZone.setDefault(zone)
                }
            }
        }
}

/**
 * Draws [content] as [case] says and records it as
 * `src/test/screenshots/<screen>-<case>.png`.
 *
 * [content] is handed the state to draw; the window and locale are
 * [ScreenVariantRule]'s, which must wrap this rule. The whole screen is
 * recorded, every window on it, so a state a screen shows in a dialog or a
 * sheet -- a window of its own -- is in the reference too.
 */
@OptIn(ExperimentalRoborazziApi::class)
public fun ComposeContentTestRule.captureScreen(
    screen: String,
    case: ScreenshotCase,
    content: @Composable (ScreenState) -> Unit,
) {
    setScreen(fontScale = case.variant.fontScale, darkTheme = case.variant.darkTheme) {
        // The whole window, as the app's navigation host gives a screen: a
        // state view that sizes to its own content is then drawn where it
        // would be, and every reference of a screen is the same size.
        Box(modifier = Modifier.fillMaxSize()) { content(case.state) }
    }
    waitForIdle()
    captureScreenRoboImage("src/test/screenshots/$screen-${case.name}.png")
}

/**
 * The failure a screen shows when the server cannot be reached, phrased by the
 * same mapping production uses rather than written out here.
 */
public fun offlineFailure(): BeamFailure = BeamException.Network("connection refused", retryable = true).toFailure()

private const val RTL_PSEUDO_LOCALE = "ar-rXB"
