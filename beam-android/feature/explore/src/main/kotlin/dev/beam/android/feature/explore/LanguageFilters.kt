package dev.beam.android.feature.explore

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.stringResource
import java.util.Locale

/** The audio and subtitle language filters, each only where there is a language to choose. */
internal fun LazyListScope.languageFilters(
    state: ExploreUiState,
    onAudioLanguageChange: (String?) -> Unit,
    onSubtitleLanguageChange: (String?) -> Unit,
) {
    if (state.languages.audio.isNotEmpty()) {
        item(key = "audio-language") {
            LanguageChip(
                languages = state.languages.audio,
                selected = state.audioLanguage,
                any = R.string.explore_filter_any_audio,
                chosen = R.string.explore_filter_audio,
                onChange = onAudioLanguageChange,
            )
        }
    }
    if (state.languages.subtitle.isNotEmpty()) {
        item(key = "subtitle-language") {
            LanguageChip(
                languages = state.languages.subtitle,
                selected = state.subtitleLanguage,
                any = R.string.explore_filter_any_subtitles,
                chosen = R.string.explore_filter_subtitles,
                onChange = onSubtitleLanguageChange,
            )
        }
    }
}

/** A chip that opens a menu: [any] while nothing is [selected], else [chosen] naming it. */
@Composable
private fun LanguageChip(
    languages: List<String>,
    selected: String?,
    @StringRes any: Int,
    @StringRes chosen: Int,
    onChange: (String?) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    val choose = { language: String? ->
        expanded = false
        onChange(language)
    }

    Box {
        FilterChip(
            selected = selected != null,
            onClick = { expanded = true },
            label = {
                Text(selected?.let { stringResource(chosen, languageName(it)) } ?: stringResource(any))
            },
            trailingIcon = { Icon(Icons.Rounded.ArrowDropDown, contentDescription = null) },
        )
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            DropdownMenuItem(text = { Text(stringResource(any)) }, onClick = { choose(null) })
            languages.sortedBy(::languageName).forEach { language ->
                DropdownMenuItem(
                    text = { Text(languageName(language)) },
                    onClick = { choose(language) },
                )
            }
        }
    }
}

/** A language tag in the device's own language; one the platform cannot name stays as it is. */
private fun languageName(tag: String): String =
    Locale.forLanguageTag(tag).getDisplayLanguage(Locale.getDefault()).ifBlank { tag }
