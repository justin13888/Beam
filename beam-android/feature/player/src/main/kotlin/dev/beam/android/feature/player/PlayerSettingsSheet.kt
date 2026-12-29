package dev.beam.android.feature.player

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import dev.beam.android.core.designsystem.BeamAlpha
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamBottomSheet
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.player.TrackOption
import dev.beam.android.core.model.UiText
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.rememberEntryFocus
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.currentChapter

/** The speeds the sheet offers, slowest first. */
internal val PLAYBACK_SPEEDS: List<Float> = listOf(0.5f, 0.75f, 1f, 1.25f, 1.5f, 2f)

/**
 * Subtitles, audio, version, speed, chapters, the way out to another app and the
 * stats, in one sheet over the picture.
 *
 * Every row applies at once and the sheet stays open, except those that change
 * what is on screen -- a version, a chapter, another app, the stats -- which close it:
 * the viewer then sees that happen. A track the device cannot decode is listed, greyed, rather than
 * hidden (see [TrackOption.isSupported]).
 */
@Composable
internal fun PlayerSettingsSheet(
    playback: PlaybackUiState,
    sources: List<MediaSourceView>,
    onSubtitle: (String?) -> Unit,
    onAudio: (String) -> Unit,
    onSource: (MediaSourceView) -> Unit,
    onSpeed: (Float) -> Unit,
    onChapter: (Chapter) -> Unit,
    onOpenElsewhere: (() -> Unit)?,
    elsewhereFailure: UiText?,
    isStatsOpen: Boolean,
    onStats: (Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    BeamBottomSheet(onDismissRequest = onDismiss) {
        PlayerSettingsContent(
            playback = playback,
            sources = sources,
            onSubtitle = onSubtitle,
            onAudio = onAudio,
            onSource = onSource,
            onSpeed = onSpeed,
            onChapter = onChapter,
            onOpenElsewhere = onOpenElsewhere,
            elsewhereFailure = elsewhereFailure,
            isStatsOpen = isStatsOpen,
            onStats = onStats,
        )
    }
}

/** The sheet's rows, apart from the sheet, so they render in a plain test. */
@Composable
internal fun PlayerSettingsContent(
    playback: PlaybackUiState,
    sources: List<MediaSourceView>,
    onSubtitle: (String?) -> Unit,
    onAudio: (String) -> Unit,
    onSource: (MediaSourceView) -> Unit,
    onSpeed: (Float) -> Unit,
    modifier: Modifier = Modifier,
    onChapter: (Chapter) -> Unit = {},
    onOpenElsewhere: (() -> Unit)? = null,
    elsewhereFailure: UiText? = null,
    isStatsOpen: Boolean = false,
    onStats: (Boolean) -> Unit = {},
) {
    val playingFile = playback.request?.fileId
    LazyColumn(
        modifier = modifier.fillMaxWidth().entryFocus(rememberEntryFocus()),
        contentPadding = PaddingValues(bottom = BeamSpacing.ExtraLarge),
    ) {
        item(key = "subtitles-header") { SectionHeader(title = stringResource(R.string.player_subtitles)) }
        item(key = "subtitles-off") {
            ChoiceRow(
                label = stringResource(R.string.player_subtitles_off),
                selected = playback.subtitleTracks.none { it.isSelected },
                onClick = { onSubtitle(null) },
            )
        }
        items(playback.subtitleTracks, key = { "subtitle-${it.id}" }) { track ->
            TrackRow(track = track, onClick = { onSubtitle(track.id) })
        }

        if (playback.audioTracks.size > 1) {
            item(key = "audio-header") { SectionHeader(title = stringResource(R.string.player_audio)) }
            items(playback.audioTracks, key = { "audio-${it.id}" }) { track ->
                TrackRow(track = track, onClick = { onAudio(track.id) })
            }
        }

        if (sources.size > 1) {
            item(key = "versions-header") { SectionHeader(title = stringResource(R.string.player_version)) }
            items(sources, key = { "source-${it.fileId}" }) { source ->
                ChoiceRow(
                    label = sourceLabel(source),
                    supporting = Format.fileSize(source.sizeBytes),
                    selected = playingFile != null && source.holds(playingFile),
                    onClick = { onSource(source) },
                )
            }
        }

        item(key = "speed-header") { SectionHeader(title = stringResource(R.string.player_speed)) }
        items(PLAYBACK_SPEEDS, key = { "speed-$it" }) { speed ->
            ChoiceRow(
                label =
                    if (speed == 1f) {
                        stringResource(R.string.player_speed_normal)
                    } else {
                        stringResource(R.string.player_speed_multiplier, speed.toString())
                    },
                selected = playback.speed == speed,
                onClick = { onSpeed(speed) },
            )
        }

        val chapters = playback.part?.chapters.orEmpty()
        if (chapters.isNotEmpty()) {
            val current = currentChapter(chapters, playback.positionMs)?.toInt()
            item(key = "chapters-header") { SectionHeader(title = stringResource(R.string.player_chapters)) }
            itemsIndexed(chapters, key = { index, _ -> "chapter-$index" }) { index, chapter ->
                ChoiceRow(
                    label = chapterTitle(chapters, index),
                    supporting = Format.timecode(chapter.startMs / 1_000.0),
                    selected = index == current,
                    onClick = { onChapter(chapter) },
                )
            }
        }

        if (onOpenElsewhere != null) {
            item(key = "elsewhere") {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.player_open_elsewhere)) },
                    supportingContent = {
                        Text(
                            elsewhereFailure?.asString()
                                ?: stringResource(R.string.player_open_elsewhere_description),
                        )
                    },
                    modifier = Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onOpenElsewhere),
                )
            }
        }

        item(key = "stats") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.player_stats)) },
                supportingContent = { Text(stringResource(R.string.player_stats_description)) },
                trailingContent = { Switch(checked = isStatsOpen, onCheckedChange = null) },
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .toggleable(value = isStatsOpen, role = Role.Switch, onValueChange = onStats),
            )
        }
    }
}

@Composable
private fun TrackRow(
    track: TrackOption,
    onClick: () -> Unit,
) {
    ChoiceRow(
        label = track.label,
        supporting = if (track.isSupported) null else stringResource(R.string.player_track_unsupported),
        selected = track.isSelected,
        enabled = track.isSupported,
        onClick = onClick,
    )
}

@Composable
private fun ChoiceRow(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    supporting: String? = null,
    enabled: Boolean = true,
) {
    ListItem(
        headlineContent = {
            Text(
                text = label,
                color =
                    if (enabled) {
                        MaterialTheme.colorScheme.onSurface
                    } else {
                        MaterialTheme.colorScheme.onSurface.copy(alpha = BeamAlpha.DisabledContent)
                    },
            )
        },
        supportingContent = supporting?.let { { Text(it) } },
        trailingContent = {
            if (selected) Icon(Icons.Rounded.Check, contentDescription = null)
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .semantics { this.selected = selected }
                .clickable(enabled = enabled, role = Role.RadioButton, onClick = onClick),
    )
}

/**
 * What a version is called: its resolution, codec and HDR format, which are
 * what tell two versions of one title apart, and how many parts it plays.
 */
@Composable
internal fun sourceLabel(source: MediaSourceView): String {
    val resolution = Format.resolution(source.width, source.height).takeIf { it.isNotEmpty() }
    val codec = source.videoCodec?.uppercase()
    val parts =
        source.parts.size
            .takeIf { it > 1 }
            ?.let { pluralStringResource(R.plurals.player_source_parts, it, it) }
    val fallback = stringResource(R.string.player_version)
    return listOfNotNull(resolution, codec, source.hdrFormat, parts).joinMetadata().ifEmpty { fallback }
}

/**
 * Whether [fileId] is this source's: its first file, or any part. A
 * multi-part movie playing its second part is still that version playing.
 */
internal fun MediaSourceView.holds(fileId: String): Boolean = this.fileId == fileId || parts.any { it.fileId == fileId }
