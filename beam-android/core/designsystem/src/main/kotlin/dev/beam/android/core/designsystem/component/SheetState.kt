package dev.beam.android.core.designsystem.component

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SheetState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import dev.beam.android.core.designsystem.LocalIsTelevision

/**
 * The state of a bottom sheet that is a list to choose from.
 *
 * On a television it opens to its full height at once: there is no finger to
 * drag a half-open one up with, and the rows below the fold would be reached
 * by the remote without being seen.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
public fun rememberBeamSheetState(): SheetState =
    rememberModalBottomSheetState(skipPartiallyExpanded = LocalIsTelevision.current)
