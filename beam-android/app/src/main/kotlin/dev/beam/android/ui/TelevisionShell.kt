package dev.beam.android.ui

import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.TelevisionOverscan
import dev.beam.android.core.ui.ProvideListInsets
import dev.beam.android.core.ui.ProvideRemoteFocus
import dev.beam.android.navigation.TopLevel

/**
 * The tabs a television shows. Not downloads: a television is not taken
 * anywhere, and has little storage to fill (#65).
 */
internal val televisionTabs: List<TopLevel> = TopLevel.entries - TopLevel.Downloads

/**
 * What stands around the screens on a television: the tabs in a rail the
 * remote reaches by going left, and everything clear of the edge the
 * television may cut off (#65).
 *
 * [content] stays in the one place whether or not the screen is
 * [isImmersive], so that the screen under the player keeps its state while
 * the player has the window: the remote returns to the tile it left.
 *
 * @param banner stands above the screens, except the immersive ones.
 */
@Composable
internal fun TelevisionShell(
    isImmersive: Boolean,
    selectedTab: TopLevel,
    onSelectTab: (TopLevel) -> Unit,
    modifier: Modifier = Modifier,
    banner: @Composable () -> Unit = {},
    content: @Composable (Modifier) -> Unit,
) {
    Surface(modifier.fillMaxSize()) {
        ProvideRemoteFocus { followed ->
            Row(Modifier.fillMaxSize().then(followed)) {
                if (!isImmersive) TelevisionRail(selectedTab, onSelectTab)
                val margin = TelevisionOverscan.only(WindowInsetsSides.Top + WindowInsetsSides.End)
                Column(
                    Modifier
                        .weight(1f)
                        .then(if (isImmersive) Modifier else Modifier.windowInsetsPadding(margin)),
                ) {
                    if (!isImmersive) banner()
                    ProvideListInsets(margin = TelevisionOverscan) { measured ->
                        content(Modifier.fillMaxSize().then(measured))
                    }
                }
            }
        }
    }
}

@Composable
private fun TelevisionRail(
    selectedTab: TopLevel,
    onSelectTab: (TopLevel) -> Unit,
) {
    val selected = remember { FocusRequester() }
    NavigationRail(
        // Entered at the tab the viewer is in, not at whichever is level with
        // the row they came from.
        modifier = Modifier.focusProperties { onEnter = { selected.requestFocus() } }.focusGroup(),
        windowInsets = TelevisionOverscan.only(WindowInsetsSides.Vertical + WindowInsetsSides.Start),
    ) {
        televisionTabs.forEach { tab ->
            NavigationRailItem(
                selected = tab == selectedTab,
                onClick = { onSelectTab(tab) },
                icon = { Icon(tab.icon(), contentDescription = null) },
                label = { Text(stringResource(tab.label())) },
                modifier = if (tab == selectedTab) Modifier.focusRequester(selected) else Modifier,
            )
        }
    }
}
