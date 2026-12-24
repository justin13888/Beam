package dev.beam.android.feature.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.SubtitleMode

/**
 * The viewer's audio and subtitle languages and subtitle mode (issue #329),
 * which the server reads to name the tracks playback starts on. Stored on the
 * server rather than on this device, so every device starts on the same ones.
 */
internal fun LazyListScope.languagePreferenceItems(
    languages: LanguagePreferences,
    onChange: (LanguagePreferences) -> Unit,
) {
    item(key = "audio-languages") {
        LanguageListRow(
            title = R.string.settings_audio_languages,
            languages = languages.audioLanguages,
            whenEmpty = R.string.settings_languages_file_default,
            onChange = { onChange(languages.copy(audioLanguages = it)) },
        )
    }
    item(key = "subtitle-mode") {
        // Cycles, as every three-way choice on this screen does.
        ListItem(
            headlineContent = { Text(stringResource(R.string.settings_subtitles)) },
            supportingContent = { Text(stringResource(languages.subtitleMode.label())) },
            modifier =
                Modifier
                    .fillMaxWidth()
                    .clickable {
                        onChange(languages.copy(subtitleMode = languages.subtitleMode.next()))
                    },
        )
    }
    item(key = "subtitle-languages") {
        LanguageListRow(
            title = R.string.settings_subtitle_languages,
            languages = languages.subtitleLanguages,
            whenEmpty = R.string.settings_languages_file_default,
            onChange = { onChange(languages.copy(subtitleLanguages = it)) },
        )
    }
}

/** The modes a viewer can choose: every one but the stand-in for a mode a newer client chose. */
private val subtitleModes = SubtitleMode.entries - SubtitleMode.UNKNOWN

/** The mode a tap moves to: the next choice, or the first from a mode this build does not know. */
internal fun SubtitleMode.next(): SubtitleMode = subtitleModes[(subtitleModes.indexOf(this) + 1) % subtitleModes.size]

@StringRes
internal fun SubtitleMode.label(): Int =
    when (this) {
        SubtitleMode.OFF -> R.string.settings_subtitle_mode_off
        SubtitleMode.FORCED_ONLY -> R.string.settings_subtitle_mode_forced_only
        SubtitleMode.ON -> R.string.settings_subtitle_mode_on
        SubtitleMode.UNKNOWN -> R.string.settings_subtitle_mode_unknown
    }

/**
 * The languages typed into the editor, most preferred first: separated by
 * commas, each trimmed, blanks dropped. What each names is the server's to
 * decide, so nothing is checked here.
 */
internal fun parseLanguages(text: String): List<String> = text.split(',').map { it.trim() }.filter { it.isNotEmpty() }

@Composable
private fun LanguageListRow(
    @StringRes title: Int,
    languages: List<String>,
    @StringRes whenEmpty: Int,
    onChange: (List<String>) -> Unit,
) {
    var editing by remember { mutableStateOf(false) }
    ListItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = {
            Text(if (languages.isEmpty()) stringResource(whenEmpty) else languages.joinToString(", "))
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable { editing = true },
    )
    if (editing) {
        var text by remember { mutableStateOf(languages.joinToString(", ")) }
        AlertDialog(
            onDismissRequest = { editing = false },
            title = { Text(stringResource(title)) },
            text = {
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text(stringResource(R.string.settings_languages_editor_label)) },
                    supportingText = { Text(stringResource(R.string.settings_languages_editor_hint)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        editing = false
                        onChange(parseLanguages(text))
                    },
                ) { Text(stringResource(R.string.settings_save)) }
            },
            dismissButton = {
                TextButton(
                    onClick = { editing = false },
                ) { Text(stringResource(R.string.settings_cancel)) }
            },
        )
    }
}
