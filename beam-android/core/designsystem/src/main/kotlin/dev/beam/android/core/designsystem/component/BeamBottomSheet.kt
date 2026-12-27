package dev.beam.android.core.designsystem.component

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import dev.beam.android.core.designsystem.LocalIsTelevision

/**
 * A bottom sheet that is a list to choose from.
 *
 * On a television it opens to its full height at once, as there is no finger
 * to drag a half-open one up with, and it takes no drags at all. Those cost
 * more than they look: with them on, the list scrolling to the row the remote
 * is put on stops the sheet where its opening had got to, and back no longer
 * closes it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
public fun BeamBottomSheet(
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val isTelevision = LocalIsTelevision.current
    ModalBottomSheet(
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = isTelevision),
        sheetGesturesEnabled = !isTelevision,
        dragHandle = { SheetDragHandle() },
        content = content,
    )
}
