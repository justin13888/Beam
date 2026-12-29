package dev.beam.android.feature.explore

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.ui.RemoteTextInput

/** What is searched for, with a button to clear it once there is something. */
@Composable
internal fun SearchField(
    query: String,
    onQueryChange: (String) -> Unit,
    placeholder: String = stringResource(R.string.explore_search_placeholder),
) {
    val isTelevision = LocalIsTelevision.current
    val field = remember { FocusRequester() }
    RemoteTextInput { fieldModifier ->
        OutlinedTextField(
            value = query,
            onValueChange = onQueryChange,
            singleLine = true,
            placeholder = { Text(placeholder) },
            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
            trailingIcon = {
                if (query.isNotEmpty()) {
                    IconButton(
                        onClick = {
                            onQueryChange("")
                            // The button goes with the query, and would take
                            // a television's remote with it.
                            if (isTelevision) field.requestFocus()
                        },
                    ) {
                        Icon(
                            Icons.Rounded.Close,
                            contentDescription = stringResource(R.string.explore_clear_search),
                        )
                    }
                }
            },
            modifier =
                fieldModifier
                    .focusRequester(field)
                    .fillMaxWidth()
                    .padding(horizontal = BeamSpacing.Medium, vertical = BeamSpacing.Small),
        )
    }
}
