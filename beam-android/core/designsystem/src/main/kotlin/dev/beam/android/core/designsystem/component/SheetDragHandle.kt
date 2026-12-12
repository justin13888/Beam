package dev.beam.android.core.designsystem.component

import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp

/**
 * The drag handle every bottom sheet uses in place of Material's default.
 *
 * Material's handle is 32dp wide but carries the sheet's collapse and dismiss
 * actions, so a screen reader or switch user has to hit a target narrower than
 * the 48dp minimum. This one is 48dp wide; it is otherwise the same (#531).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
public fun SheetDragHandle() {
    BottomSheetDefaults.DragHandle(width = 48.dp)
}
