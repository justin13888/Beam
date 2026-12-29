package dev.beam.android.feature.explore

import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource

/** The ways into the catalog that are not a list of titles. */
public class CatalogLinks(
    /** Opens every collection. */
    internal val onOpenCollections: () -> Unit,
    /** Opens the people the catalog credits. */
    internal val onOpenPeople: () -> Unit,
)

/** [links] as chips, first in the row the filters are in. */
internal fun LazyListScope.catalogLinks(links: CatalogLinks) {
    item(key = "collections") {
        LinkChip(stringResource(R.string.collections_title), Icons.Rounded.Collections, links.onOpenCollections)
    }
    item(key = "people") {
        LinkChip(stringResource(R.string.people_title), Icons.Rounded.Groups, links.onOpenPeople)
    }
}

@Composable
private fun LinkChip(
    label: String,
    icon: ImageVector,
    onClick: () -> Unit,
) {
    AssistChip(
        onClick = onClick,
        label = { Text(label) },
        leadingIcon = { Icon(icon, contentDescription = null) },
    )
}
