package dev.beam.android.core.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.exclude
import androidx.compose.foundation.layout.onConsumedWindowInsetsChanged
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.plus
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity

private val NoInsets: WindowInsets = WindowInsets(0, 0, 0, 0)

/**
 * How much of the bottom of the screen the system still covers, once whatever
 * chrome stands there has taken its share. Nothing, unless
 * [ProvideListInsets] says otherwise.
 *
 * A composition local because content padding is a value, and only a modifier
 * can see which insets were already consumed above it.
 */
private val LocalListInsets: ProvidableCompositionLocal<WindowInsets> =
    compositionLocalOf { NoInsets }

/**
 * The system bar and any cutout at the bottom of the window: what a navigation
 * bar of the app's own keeps clear of, so under one nothing is left over. Not
 * the keyboard, which such a bar does not consume.
 */
private val bottomInsets: WindowInsets
    @Composable get() = WindowInsets.systemBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Bottom)

/**
 * Lets the lists in [content] run under the system navigation bar and still
 * bring their last row clear of it, through [listContentPadding].
 *
 * @param margin what the lists keep clear of besides the system's own bars:
 *   the edge a television may cut off.
 * @param content is given the modifier that measures what is left to clear,
 *   and must put it on the layout holding the lists.
 */
@Composable
public fun ProvideListInsets(
    margin: WindowInsets = NoInsets,
    content: @Composable (Modifier) -> Unit,
) {
    // Unknown until the modifier is attached, and until then nothing is added:
    // a phone's list must not start with a gap and lose it a frame later.
    var consumed by remember { mutableStateOf<WindowInsets?>(null) }
    val bottom = bottomInsets.union(margin.only(WindowInsetsSides.Bottom))
    val remaining = consumed?.let { bottom.exclude(it) } ?: NoInsets
    CompositionLocalProvider(LocalListInsets provides remaining) {
        content(Modifier.onConsumedWindowInsetsChanged { consumed = it })
    }
}

/**
 * [padding], and room after the last row to scroll it clear of the system
 * navigation bar. Every list that reaches the bottom of the screen takes its
 * content padding from here.
 */
@Composable
public fun listContentPadding(padding: PaddingValues): PaddingValues {
    val insets = LocalListInsets.current
    val density = LocalDensity.current
    return remember(padding, insets, density) { padding + insets.asPaddingValues(density) }
}

/** Keeps content that does not scroll clear of the system navigation bar. */
@Composable
public fun Modifier.clearOfNavigationBar(): Modifier = windowInsetsPadding(bottomInsets)
