package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.adaptive.Posture
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalDensity

/**
 * How the player divides the window between the picture and its controls.
 *
 * Flat -- a phone in either orientation, a tablet, an open foldable -- the
 * controls sit over the picture. Half-open with the fold across the screen,
 * the tabletop posture, the picture takes the upright half above the fold and
 * the controls the half lying on the table below it, where a thumb reaches
 * them without covering the film (#533).
 */
internal sealed interface PlayerPosture {
    /** Controls over the picture. */
    data object Flat : PlayerPosture

    /**
     * The picture above the fold and the controls below it.
     *
     * @property foldTop the fold's top edge, in pixels from the window's top.
     * @property foldBottom its bottom edge; the same as [foldTop] for a fold
     *   with no width, below it for a hinge that hides part of the screen.
     */
    data class Tabletop(
        val foldTop: Float,
        val foldBottom: Float,
    ) : PlayerPosture
}

/**
 * The player's layout for the window's [posture].
 *
 * Tabletop only when the posture says so and names the fold across the
 * screen; a posture with no horizontal fold to split at lays out flat.
 */
internal fun playerPostureOf(posture: Posture): PlayerPosture {
    if (!posture.isTabletop) return PlayerPosture.Flat
    val fold = posture.hingeList.firstOrNull { !it.isVertical } ?: return PlayerPosture.Flat
    return PlayerPosture.Tabletop(foldTop = fold.bounds.top, foldBottom = fold.bounds.bottom)
}

/**
 * Places the [video] and the [controls] for [posture]: one over the other, or
 * either side of the fold.
 *
 * The fold is reported in window coordinates, so the split is measured from
 * where this layout itself sits in the window; the player is edge to edge, so
 * in practice that is the window's top.
 */
@Composable
internal fun PlayerFrame(
    posture: PlayerPosture,
    modifier: Modifier = Modifier,
    video: @Composable (Modifier) -> Unit,
    controls: @Composable (Modifier) -> Unit,
) {
    when (posture) {
        PlayerPosture.Flat -> {
            Box(modifier = modifier.fillMaxSize()) {
                video(Modifier.fillMaxSize())
                controls(Modifier.fillMaxSize())
            }
        }

        is PlayerPosture.Tabletop -> {
            var top by remember { mutableFloatStateOf(0f) }
            val density = LocalDensity.current
            val above = with(density) { (posture.foldTop - top).coerceAtLeast(0f).toDp() }
            val fold = with(density) { (posture.foldBottom - posture.foldTop).coerceAtLeast(0f).toDp() }
            Column(
                modifier =
                    modifier
                        .fillMaxSize()
                        .onGloballyPositioned { top = it.positionInWindow().y },
            ) {
                video(Modifier.fillMaxWidth().height(above))
                Spacer(Modifier.height(fold))
                controls(Modifier.fillMaxWidth().weight(1f))
            }
        }
    }
}
