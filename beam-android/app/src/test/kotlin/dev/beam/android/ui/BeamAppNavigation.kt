package dev.beam.android.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction

private val scrollsVertically =
    hasScrollToNodeAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange)

internal fun ComposeTestRule.openTab(label: String) {
    onAllNodesWithText(label).onFirst().performClick()
    waitForIdle()
}

/** Opens the row reading [label], which may be below the fold. */
internal fun ComposeTestRule.openRow(label: String) {
    frontList().performScrollToNode(hasText(label))
    // Not a touch: the row may be partly under the edge it was scrolled to.
    onAllNodes(hasText(label) and hasClickAction())
        .onLast()
        .performSemanticsAction(SemanticsActions.OnClick)
    waitForIdle()
}

internal fun ComposeTestRule.openAdmin() {
    openTab("Settings")
    openRow("Administration")
}

/** The metadata page of the title whose row reads [label]. */
internal fun ComposeTestRule.openTitleMetadata(label: String) {
    openAdmin()
    openRow("Fix matches and lock fields")
    openRow(label)
}

/** The list on screen, or the one opened from it where both are. */
internal fun ComposeTestRule.frontList(): SemanticsNodeInteraction {
    val lists = onAllNodes(scrollsVertically)
    val nodes = lists.fetchSemanticsNodes()
    return lists[nodes.indices.maxBy { nodes[it].boundsInWindow.left }]
}
