package dev.beam.android.feature.detail

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Block
import androidx.compose.material.icons.rounded.Bolt
import androidx.compose.material.icons.rounded.Memory
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.SheetDragHandle
import dev.beam.android.core.designsystem.component.rememberBeamSheetState
import dev.beam.android.core.ffi.asUiText
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.rememberEntryFocus
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.RejectedSource
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.SourceSelection

/**
 * The files behind a title, and whether this device can play each one.
 *
 * Unplayable sources are listed, disabled, with the reason -- never hidden.
 * Beam does not transcode ([ADR-0004]), so "this device cannot play this file"
 * is a permanent property of the pairing and something the viewer may need to
 * act on: transcode it themselves, or watch on another device. A source that
 * silently vanished would leave them unable to tell a missing file from an
 * unplayable one.
 *
 * A source the core set aside only because another suited the policy better
 * ([RejectionCause.NotBestMatch]) plays here, so it stays choosable: picking it
 * pins that file for playback, which is what `QualityPolicy.Specific` is for.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
internal fun SourcePicker(
    sources: List<MediaSourceView>,
    selection: SourceSelection?,
    onPick: (MediaSourceView) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val rejections: Map<String, RejectedSource> =
        selection?.rejected.orEmpty().associateBy { it.fileId }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        modifier = modifier,
        sheetState = rememberBeamSheetState(),
        dragHandle = { SheetDragHandle() },
    ) {
        Column(modifier = Modifier.navigationBarsPadding()) {
            Text(
                text = stringResource(R.string.detail_choose_source),
                style = MaterialTheme.typography.titleLarge,
                modifier =
                    Modifier
                        .padding(
                            start = BeamSpacing.Medium,
                            end = BeamSpacing.Medium,
                            bottom = BeamSpacing.Small,
                        ).semantics { heading() },
            )
            // The core says which rule chose the file, and why each other file
            // was set aside; the words for both come from resources (#544).
            selection?.reason?.let { reason ->
                Text(
                    text = reason.asUiText().asString(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier =
                        Modifier.padding(
                            start = BeamSpacing.Medium,
                            end = BeamSpacing.Medium,
                            bottom = BeamSpacing.Medium,
                        ),
                )
            }

            LazyColumn(modifier = Modifier.entryFocus(rememberEntryFocus())) {
                items(sources, key = { it.fileId }) { source ->
                    val rejection = rejections[source.fileId]
                    val isSelected = selection?.source?.fileId == source.fileId
                    val playable = rejection.isChoosable()

                    ListItem(
                        headlineContent = { Text(source.describe()) },
                        supportingContent = {
                            Text(
                                text =
                                    rejection?.cause?.asUiText()?.asString()
                                        ?: source.detailLine()
                                        ?: playabilityNote(selection, isSelected),
                            )
                        },
                        leadingContent = {
                            Icon(
                                imageVector = source.icon(selection, rejection),
                                contentDescription = null,
                            )
                        },
                        colors =
                            if (playable) {
                                ListItemDefaults.colors()
                            } else {
                                // Greyed rather than removed: the file exists, and
                                // the viewer is entitled to know it exists and why
                                // it will not play here.
                                ListItemDefaults.colors(
                                    headlineColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                    supportingColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                    leadingIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            },
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .then(
                                    if (playable) {
                                        // A choice among files, so a screen
                                        // reader says which one is chosen.
                                        Modifier.selectable(
                                            selected = isSelected,
                                            role = Role.RadioButton,
                                            onClick = { onPick(source) },
                                        )
                                    } else {
                                        Modifier
                                    },
                                ),
                    )
                }
            }
        }
    }
}

/** "1080p · HEVC · MKV · 4.2 GB". */
@Composable
internal fun MediaSourceView.describe(): String =
    listOfNotNull(
        Format.resolution(width, height).takeIf(String::isNotEmpty),
        videoCodec?.uppercase(),
        container?.uppercase(),
        Format.fileSize(sizeBytes).takeIf(String::isNotEmpty),
    ).joinMetadata()

/** The second line: bitrate, HDR, and how many audio tracks. */
@Composable
internal fun MediaSourceView.detailLine(): String? {
    val trackCount = audioTracks.size
    val audioTracksLabel =
        if (trackCount > 1) pluralStringResource(R.plurals.detail_source_audio_tracks, trackCount, trackCount) else null
    return listOfNotNull(
        Format.bitrate(bitRate).takeIf(String::isNotEmpty),
        hdrFormat?.uppercase(),
        audioTracksLabel,
    ).joinMetadata().takeIf(String::isNotBlank)
}

@Composable
private fun playabilityNote(
    selection: SourceSelection?,
    isSelected: Boolean,
): String =
    when {
        !isSelected -> {
            stringResource(R.string.detail_source_playable)
        }

        selection?.playability is Playability.Software -> {
            stringResource(R.string.detail_source_software)
        }

        else -> {
            stringResource(R.string.detail_source_hardware)
        }
    }

/**
 * Whether the viewer can pick a source with this rejection, or with none.
 *
 * Keyed on the cause rather than on [uniffi.beam_client_core.RejectionReason.EXCLUDED_BY_POLICY]:
 * that reason also covers [RejectionCause.NoLongerAvailable], a file that is
 * gone and so cannot be played however it is picked.
 */
private fun RejectedSource?.isChoosable(): Boolean = this == null || cause is RejectionCause.NotBestMatch

private fun MediaSourceView.icon(
    selection: SourceSelection?,
    rejection: RejectedSource?,
): ImageVector =
    when {
        !rejection.isChoosable() -> Icons.Rounded.Block

        selection?.source?.fileId == fileId &&
            selection.playability is Playability.Software -> Icons.Rounded.Memory

        else -> Icons.Rounded.Bolt
    }
