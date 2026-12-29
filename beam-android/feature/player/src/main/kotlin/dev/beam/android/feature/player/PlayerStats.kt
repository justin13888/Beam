package dev.beam.android.feature.player

import android.content.ClipData
import android.content.res.Resources
import android.os.Build
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.dp
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamVideoColors
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.joinMetadata
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.beam_client_core.MediaSourceView
import java.util.Locale

/** One line of the stats. */
internal data class StatRow(
    @param:StringRes val label: Int,
    val value: String,
)

/**
 * The rows to show; one whose value nobody knows is left out.
 *
 * A copy of them is made to be pasted in public, so a row holds only what is
 * named here, and never a title, a file name, an id, an address, a
 * television's name, or how long the film is.
 *
 * [stats] is null while this device measures nothing, as when a television
 * plays the file.
 */
internal fun statRows(
    state: PlayerScreenState,
    stats: PlaybackStats?,
    resources: Resources,
): List<StatRow> {
    val playback = state.playback
    val fileId = playback.part?.fileId ?: playback.request?.fileId
    val source = state.sources.firstOrNull { fileId != null && it.holds(fileId) }
    val delivery = if (playback.castingTo == null) R.string.player_stats_here else R.string.player_stats_elsewhere
    // The catalogue describes the tracks of a source's first part alone.
    val described = source?.takeIf { (it.parts.firstOrNull()?.fileId ?: it.fileId) == fileId }
    // Which of several plays is only known of what this device plays.
    val onlyAudio = described?.audioTracks?.singleOrNull()
    val video = stats?.video
    val audio = stats?.audio
    return listOfNotNull(
        R.string.player_stats_delivery to resources.getString(delivery),
        R.string.player_stats_container to source?.container,
        R.string.player_stats_video to
            listOfNotNull(
                video?.codec ?: described?.videoCodec,
                size(video?.width, video?.height) ?: size(described?.width?.toInt(), described?.height?.toInt()),
                video?.frameRate?.let { String.format(Locale.US, "%.3f fps", it) },
                described?.hdrFormat,
            ).joinMetadata(resources),
        R.string.player_stats_audio to
            listOfNotNull(
                audio?.codec ?: onlyAudio?.codec,
                (audio?.channels ?: onlyAudio?.channels)?.let { "$it ch" },
                audio?.sampleRate?.let { "$it Hz" },
            ).joinMetadata(resources),
        R.string.player_stats_video_decoder to stats?.videoDecoder,
        R.string.player_stats_audio_decoder to stats?.audioDecoder,
        R.string.player_stats_bit_rate to Format.bitrate(source?.averageBitRate(fileId)),
        R.string.player_stats_surface to size(stats?.surfaceWidth, stats?.surfaceHeight),
        R.string.player_stats_dropped to
            stats?.droppedFrames?.let {
                resources.getString(R.string.player_stats_dropped_of, it, stats.totalFrames ?: it)
            },
        R.string.player_stats_buffer to stats?.bufferedMs?.let(::seconds),
        R.string.player_stats_connection to Format.bitrate(stats?.connectionBitsPerSecond?.toULong()),
        R.string.player_stats_stalls to
            stats?.let { if (it.stallCount == 0) "0" else "${it.stallCount} (${seconds(it.stalledMs)})" },
        R.string.player_speed to resources.getString(R.string.player_speed_multiplier, playback.speed.toString()),
        R.string.player_position to Format.timecode(playback.positionMs / MILLIS_PER_SECOND),
    ).mapNotNull { (label, value) -> value?.takeIf { it.isNotEmpty() }?.let { StatRow(label, it) } }
}

/** The rows as text to paste into a report. */
internal fun statsReport(
    rows: List<StatRow>,
    resources: Resources,
): String =
    rows.joinToString(
        separator = "\n",
        prefix = resources.getString(R.string.player_stats_report_title) + "\n",
    ) { "${resources.getString(it.label)}: ${it.value}" }

/** The whole of the playing file over its length, rather than what its video track declares. */
private fun MediaSourceView.averageBitRate(fileId: String?): ULong? {
    val part = parts.firstOrNull { it.fileId == fileId }
    val bytes = part?.sizeBytes ?: sizeBytes
    val seconds = (if (part == null) durationSecs else part.durationSecs)?.takeIf { it > 0.0 } ?: return null
    return (bytes.toDouble() * BITS_PER_BYTE / seconds).toULong()
}

private fun size(
    width: Int?,
    height: Int?,
): String? = if (width == null || height == null) null else "${width}x$height"

private fun seconds(ms: Long): String = String.format(Locale.US, "%.1f s", ms / MILLIS_PER_SECOND)

/**
 * What playback is doing, over the picture, read anew every second for as long
 * as it is there.
 *
 * Its buttons come and go with the controls. Over the bare picture a
 * television's remote drives the film, and there they would be out of its reach.
 */
@Composable
internal fun BoxScope.StatsPanel(
    state: PlayerScreenState,
    readStats: () -> PlaybackStats?,
    areControlsVisible: Boolean,
    onClose: () -> Unit,
) {
    val resources = LocalResources.current
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val isTelevision = LocalIsTelevision.current
    val currentRead by rememberUpdatedState(readStats)
    val stats by produceState(initialValue = readStats()) {
        while (true) {
            delay(REFRESH_MS)
            value = currentRead()
        }
    }
    val rows = statRows(state, stats, resources)

    Surface(
        color = BeamVideoColors.Backdrop.copy(alpha = PANEL_ALPHA),
        contentColor = BeamVideoColors.OnVideo,
        shape = MaterialTheme.shapes.medium,
        modifier =
            Modifier
                .align(Alignment.TopStart)
                .safeDrawingPadding()
                // Clear of the close button above and the seek bar below.
                .padding(start = BeamSpacing.Small, end = BeamSpacing.Small, top = 56.dp, bottom = 96.dp)
                .widthIn(max = 360.dp)
                .semantics {
                    isTraversalGroup = true
                    traversalIndex = PlayerTraversal.STATS
                },
    ) {
        Column(modifier = Modifier.verticalScroll(rememberScrollState()).padding(BeamSpacing.Small)) {
            Text(stringResource(R.string.player_stats), style = MaterialTheme.typography.labelLarge)
            if (areControlsVisible) {
                // The theme's own is too dark to read on black in a light theme.
                val colors = ButtonDefaults.textButtonColors(contentColor = BeamVideoColors.OnVideo)
                Row {
                    TextButton(
                        colors = colors,
                        onClick = {
                            scope.launch {
                                val title = resources.getString(R.string.player_stats)
                                val clip = ClipData.newPlainText(title, statsReport(rows, resources))
                                clipboard.setClipEntry(ClipEntry(clip))
                                // From Android 13 a phone says so itself.
                                if (isTelevision || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                                    Toast.makeText(context, R.string.player_stats_copied, Toast.LENGTH_SHORT).show()
                                }
                            }
                        },
                    ) { Text(stringResource(R.string.player_stats_copy)) }
                    TextButton(onClick = onClose, colors = colors) { Text(stringResource(R.string.player_stats_close)) }
                }
            }
            rows.forEach { row ->
                Row(
                    horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
                    modifier = Modifier.semantics(mergeDescendants = true) {},
                ) {
                    Text(stringResource(row.label), style = MaterialTheme.typography.labelSmall)
                    Text(row.value, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

private const val REFRESH_MS = 1_000L

private const val MILLIS_PER_SECOND = 1_000.0

private const val BITS_PER_BYTE = 8

private const val PANEL_ALPHA = 0.75f
