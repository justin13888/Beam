package dev.beam.android.core.designsystem

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.sp

// The platform font, deliberately: it is the one already loaded, it carries
// the user's own font-scale and weight settings, and it covers scripts a
// bundled font would not. Shipping a display face would cost startup time and
// break exactly the accessibility settings a media app is judged on.
private val Family = FontFamily.Default

/**
 * Tightened display and headline styles.
 *
 * The Material defaults are set for text-heavy products. A catalog is mostly
 * titles over artwork, where the default tracking reads as loose, so the
 * large styles are pulled in and weighted up while body and label text keeps
 * the baseline metrics that make long synopses readable.
 */
internal val BeamTypography =
    Typography().let { base ->
        Typography(
            displayLarge =
                base.displayLarge.copy(
                    fontFamily = Family,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = (-0.5).sp,
                ),
            displayMedium =
                base.displayMedium.copy(
                    fontFamily = Family,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = (-0.25).sp,
                ),
            displaySmall = base.displaySmall.copy(fontFamily = Family, fontWeight = FontWeight.Bold),
            headlineLarge =
                base.headlineLarge.copy(
                    fontFamily = Family,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = (-0.25).sp,
                ),
            headlineMedium =
                base.headlineMedium.copy(
                    fontFamily = Family,
                    fontWeight = FontWeight.SemiBold,
                ),
            headlineSmall =
                base.headlineSmall.copy(
                    fontFamily = Family,
                    fontWeight = FontWeight.SemiBold,
                ),
            titleLarge = base.titleLarge.copy(fontFamily = Family, fontWeight = FontWeight.SemiBold),
            titleMedium = base.titleMedium.copy(fontFamily = Family, fontWeight = FontWeight.SemiBold),
            titleSmall = base.titleSmall.copy(fontFamily = Family, fontWeight = FontWeight.Medium),
            bodyLarge = base.bodyLarge.copy(fontFamily = Family),
            bodyMedium = base.bodyMedium.copy(fontFamily = Family),
            bodySmall = base.bodySmall.copy(fontFamily = Family),
            labelLarge = base.labelLarge.copy(fontFamily = Family, fontWeight = FontWeight.Medium),
            labelMedium = base.labelMedium.copy(fontFamily = Family, fontWeight = FontWeight.Medium),
            labelSmall = base.labelSmall.copy(fontFamily = Family, fontWeight = FontWeight.Medium),
        )
    }

/**
 * [BeamTypography] for a right-to-left layout.
 *
 * Copy with no translation is still English there, and a paragraph that took
 * its direction from the layout would draw an English sentence's full stop
 * first. So each paragraph takes its direction from its first letter, and from
 * the layout only where it has none, as a number does.
 */
internal val BeamRtlTypography =
    BeamTypography.run {
        copy(
            displayLarge = displayLarge.readInOwnDirection(),
            displayMedium = displayMedium.readInOwnDirection(),
            displaySmall = displaySmall.readInOwnDirection(),
            headlineLarge = headlineLarge.readInOwnDirection(),
            headlineMedium = headlineMedium.readInOwnDirection(),
            headlineSmall = headlineSmall.readInOwnDirection(),
            titleLarge = titleLarge.readInOwnDirection(),
            titleMedium = titleMedium.readInOwnDirection(),
            titleSmall = titleSmall.readInOwnDirection(),
            bodyLarge = bodyLarge.readInOwnDirection(),
            bodyMedium = bodyMedium.readInOwnDirection(),
            bodySmall = bodySmall.readInOwnDirection(),
            labelLarge = labelLarge.readInOwnDirection(),
            labelMedium = labelMedium.readInOwnDirection(),
            labelSmall = labelSmall.readInOwnDirection(),
        )
    }

/**
 * Right, and not `Start`: `Start` follows the paragraph's direction, so it
 * would move an English line to the far side of a right-to-left layout.
 */
private fun TextStyle.readInOwnDirection(): TextStyle =
    copy(textDirection = TextDirection.Content, textAlign = TextAlign.Right)

/**
 * Styles with no Material role of their own, each derived from a role of the
 * theme's typography so the type scale stays the single source of sizes, and
 * the theme that of text direction: a screen never names a font size, and
 * neither does this object.
 */
public object BeamTextStyles {
    /** The tiny uppercase caption on codec and container badges. */
    public val Badge: TextStyle
        @Composable
        @ReadOnlyComposable
        get() = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold)

    /** Centred supporting copy inside an empty or error state. */
    public val EmptyStateBody: TextStyle
        @Composable
        @ReadOnlyComposable
        get() = MaterialTheme.typography.bodyMedium.copy(textAlign = TextAlign.Center)

    /**
     * A value read character by character -- a certificate fingerprint, a
     * payload, a log line's details -- set in the platform's monospace face
     * at the small body size.
     */
    public val Code: TextStyle
        @Composable
        @ReadOnlyComposable
        get() = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)
}
