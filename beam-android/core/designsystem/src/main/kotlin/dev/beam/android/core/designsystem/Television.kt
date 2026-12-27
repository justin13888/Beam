package dev.beam.android.core.designsystem

import android.content.Context
import android.content.pm.PackageManager
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * Whether the app is on a television (Android TV, Google TV), which is watched
 * from across a room and moved around with a remote's arrow keys.
 *
 * `FEATURE_LEANBACK`, as sign-in and the playback telemetry read it, so a
 * device is one kind of thing everywhere.
 */
public fun Context.isTelevision(): Boolean = packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)

/**
 * [isTelevision], for a composable: provided by [BeamTheme], and false outside
 * one. A device does not become a television while the app runs.
 */
public val LocalIsTelevision: ProvidableCompositionLocal<Boolean> = staticCompositionLocalOf { false }

/**
 * The edge a television may cut off: 5% of a 960x540dp screen, the margin
 * Android's TV guidelines ask for. Window insets, because it is the same
 * thing: part of the window nothing may be put in.
 */
public val TelevisionOverscan: WindowInsets =
    WindowInsets(
        left = BeamSizes.TelevisionOverscanWidth,
        top = BeamSizes.TelevisionOverscanHeight,
        right = BeamSizes.TelevisionOverscanWidth,
        bottom = BeamSizes.TelevisionOverscanHeight,
    )
