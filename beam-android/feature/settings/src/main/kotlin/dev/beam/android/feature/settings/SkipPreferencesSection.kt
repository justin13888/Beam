package dev.beam.android.feature.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.model.SkipChoice
import dev.beam.android.core.model.SkipPreferences

/** What to do as each kind of skippable stretch plays, one row to a kind. */
internal fun LazyListScope.skipPreferenceItems(
    skips: SkipPreferences,
    onChange: (SkipPreferences) -> Unit,
) {
    skipRow(R.string.settings_skip_recap, skips.recap) { onChange(skips.copy(recap = it)) }
    skipRow(R.string.settings_skip_intro, skips.intro) { onChange(skips.copy(intro = it)) }
    skipRow(R.string.settings_skip_credits, skips.credits) { onChange(skips.copy(credits = it)) }
    skipRow(R.string.settings_skip_preview, skips.preview) { onChange(skips.copy(preview = it)) }
}

/** Cycles, as every three-way choice on this screen does. */
private fun LazyListScope.skipRow(
    @StringRes title: Int,
    choice: SkipChoice,
    onChoose: (SkipChoice) -> Unit,
) {
    item(key = "skip-$title") {
        ListItem(
            headlineContent = { Text(stringResource(title)) },
            supportingContent = { Text(stringResource(choice.label())) },
            modifier = Modifier.fillMaxWidth().clickable { onChoose(choice.next()) },
        )
    }
}

private fun SkipChoice.next(): SkipChoice = SkipChoice.entries[(ordinal + 1) % SkipChoice.entries.size]

@StringRes
private fun SkipChoice.label(): Int =
    when (this) {
        SkipChoice.Button -> R.string.settings_skip_button
        SkipChoice.Automatic -> R.string.settings_skip_automatic
        SkipChoice.Nothing -> R.string.settings_skip_nothing
    }
