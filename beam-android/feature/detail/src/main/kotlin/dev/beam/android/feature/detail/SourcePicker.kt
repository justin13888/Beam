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
import androidx.compose.material3.OutlinedButton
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
import dev.beam.android.core.designsystem.component.BeamBottomSheet
import dev.beam.android.core.ffi.asUiText
import dev.beam.android.core.ffi.requiredSpeed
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
import java.util.Locale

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
 * ([RejectionCause.NotBestMatch]), or because the link would not keep up with
 * it ([RejectionCause.ExceedsLink]), plays here, so it stays choosable: picking
 * it pins that file for playback, which is what `QualityPolicy.Specific` is for.
 */
@Composable
internal fun SourcePicker(
    sources: List<MediaSourceView>,
    selection: SourceSelection?,
    onPick: (MediaSourceView) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    offersMeasuring: Boolean = false,
    isMeasuring: Boolean = false,
    onMeasure: () -> Unit = {},
) {
    val rejections: Map<String, RejectedSource> =
        selection?.rejected.orEmpty().associateBy { it.fileId }

    BeamBottomSheet(onDismissRequest = onDismiss, modifier = modifier) {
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

            selection?.linkBps?.let { bps ->
                Text(
                    text = stringResource(R.string.detail_link_speed, megabits(bps)),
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
            if (offersMeasuring) MeasureLink(isMeasuring, onMeasure)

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
                                    listOfNotNull(
                                        rejection?.cause?.asUiText()?.asString()
                                            ?: source.detailLine()
                                            ?: playabilityNote(selection, isSelected),
                                        // The cause names it itself.
                                        source
                                            .requiredSpeed()
                                            ?.takeUnless { rejection?.cause is RejectionCause.ExceedsLink }
                                            ?.asString(),
                                    ).joinMetadata(),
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

/** Measuring costs somebody money here, so it is theirs to start. */
@Composable
private fun MeasureLink(
    isMeasuring: Boolean,
    onMeasure: () -> Unit,
) {
    Column(modifier = Modifier.padding(horizontal = BeamSpacing.Medium)) {
        OutlinedButton(onClick = onMeasure, enabled = !isMeasuring) {
            Text(stringResource(if (isMeasuring) R.string.detail_measuring_link else R.string.detail_measure_link))
        }
        Text(
            text = stringResource(R.string.detail_measure_link_cost),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** `24`, or `2.4` where the tenths tell. */
private fun megabits(bitsPerSecond: ULong): String {
    val megabits = bitsPerSecond.toDouble() / 1_000_000
    return String.format(Locale.US, if (megabits < 10) "%.1f" else "%.0f", megabits)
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

/** Whether the viewer can pick a source with this rejection, or with none. */
private fun RejectedSource?.isChoosable(): Boolean = this == null || plays()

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
