package dev.beam.android.feature.libraries

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.component.BeamEmptyState
import dev.beam.android.core.ui.clearOfNavigationBar

/**
 * The detail pane beside the libraries list on a wide window, before a library
 * is opened (#533).
 *
 * A library's own contents are the explore screen filtered to it, which the
 * app's navigation host places in this pane once one is chosen; until then
 * the pane says what it is for rather than standing empty.
 */
@Composable
public fun LibraryDetailPlaceholder(modifier: Modifier = Modifier) {
    BeamEmptyState(
        title = stringResource(R.string.libraries_choose_title),
        description = stringResource(R.string.libraries_choose_description),
        icon = Icons.Rounded.VideoLibrary,
        modifier = modifier.clearOfNavigationBar(),
    )
}
