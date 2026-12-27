package dev.beam.android.core.designsystem

import android.os.Build
import androidx.annotation.ChecksSdkIntAtLeast
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.LocalRippleThemeConfiguration
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RippleDefaults
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection

/**
 * The app's theme.
 *
 * Material 3 1.4.0 ships the expressive *tokens* and several expressive
 * components, but `MaterialExpressiveTheme` itself is still `internal` in the
 * stable artifact, so the theme is assembled through `MaterialTheme` with the
 * expressive shapes and type below. Nothing is lost: the motion scheme the
 * expressive theme would install is the one those components already default
 * to. Swap the entry point when it is made public.
 *
 * In a right-to-left layout each paragraph reads in the direction of its own
 * words, so English copy with no translation there keeps its order.
 *
 * On a television whatever the remote is on wears a ring: the tint a phone puts
 * on a focused control cannot be made out from across a room, and there it is
 * the only sign of where the viewer is. The palette is always Beam's own, as a
 * television has no wallpaper to derive one from.
 *
 * @param darkTheme whether to render the dark scheme.
 * @param dynamicColor whether to derive the palette from the wallpaper. Only
 *   honoured on Android 12 and later, where the platform can supply one, and
 *   never on a television.
 */
@Composable
public fun BeamTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    dynamicColor: Boolean = true,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val isTelevision = remember(context) { context.isTelevision() }
    val isDynamic = dynamicColor && supportsDynamicColor && !isTelevision
    val colorScheme =
        when {
            isDynamic && darkTheme -> dynamicDarkColorScheme(context)
            isDynamic -> dynamicLightColorScheme(context)
            darkTheme -> BeamDarkColors
            else -> BeamLightColors
        }

    MaterialTheme(
        colorScheme = colorScheme,
        shapes = BeamShapes,
        typography =
            when (LocalLayoutDirection.current) {
                LayoutDirection.Ltr -> BeamTypography
                LayoutDirection.Rtl -> BeamRtlTypography
            },
    ) {
        CompositionLocalProvider(
            LocalIsTelevision provides isTelevision,
            LocalRippleThemeConfiguration provides
                if (isTelevision) {
                    RippleDefaults.InsetFocusRingThemeConfiguration
                } else {
                    RippleDefaults.ThemeConfiguration
                },
            content = content,
        )
    }
}

/**
 * Whether this device can supply a wallpaper-derived palette.
 *
 * Annotated so lint can see through it: without this, every caller guarding an
 * API 31 call with this property is reported as an unguarded call, and the
 * only remedies would be `@SuppressLint` at each site or repeating the version
 * check inline.
 */
public val supportsDynamicColor: Boolean
    @ChecksSdkIntAtLeast(api = Build.VERSION_CODES.S)
    get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

/** Beam's own scheme, for previews and for the brand-palette preference. */
public fun beamColorScheme(darkTheme: Boolean): ColorScheme = if (darkTheme) BeamDarkColors else BeamLightColors
