package dev.beam.android.e2e.store

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import dev.beam.android.e2e.AppDriver
import kotlin.math.abs
import dev.beam.android.feature.downloads.R as DownloadsR
import dev.beam.android.feature.player.R as PlayerR

// What the listing's screens need of the app that no journey does.

/** A list or grid that scrolls down the screen, not a shelf or a row of chips across it. */
internal val verticalList: SemanticsMatcher =
    hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange)

/** Scroll the screen's list or grid until [matcher] is drawn. */
internal fun ComposeTestRule.scrollTo(matcher: SemanticsMatcher) {
    onAllNodes(verticalList).onFirst().performScrollToNode(matcher)
}

internal fun AppDriver.downloadingSection(): SemanticsMatcher =
    hasText(string(DownloadsR.string.downloads_section_in_progress))

/** Move the scrubber to [fraction] of the whole and wait for the picture there. */
internal fun AppDriver.seekTo(
    compose: ComposeTestRule,
    fraction: Float,
) {
    val scrubber = hasContentDescription(string(PlayerR.string.player_position))
    showControls()
    compose.onNode(scrubber).performSemanticsAction(SemanticsActions.SetProgress) { it(fraction) }
    waitUntil("the seek to land") {
        compose
            .onNode(scrubber)
            .fetchSemanticsNode()
            .config
            .getOrNull(SemanticsProperties.ProgressBarRangeInfo)
            ?.let { abs(it.current - fraction) < SEEK_TOLERANCE } == true
    }
}

/** A seek lands on a frame, not exactly on the fraction asked for. */
private const val SEEK_TOLERANCE = 0.01f
