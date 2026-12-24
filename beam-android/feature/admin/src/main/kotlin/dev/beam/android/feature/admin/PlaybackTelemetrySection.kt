package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Card
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.joinMetadata
import uniffi.beam_client_core.FailureRateRow
import uniffi.beam_client_core.PlaybackTelemetrySummary
import uniffi.beam_client_core.RebufferBucketRow
import uniffi.beam_client_core.SourceSwitchRow
import uniffi.beam_client_core.SwitchTrigger

/**
 * The playback telemetry section of the admin area: what failed to play, how
 * often playback stalled, and how often it switched file.
 *
 * Counts only, never a title or a viewer -- the server keeps nothing finer.
 * The sums are the core's ([PlaybackTelemetrySummary]); this only lays them out.
 */
internal fun LazyListScope.playbackTelemetry(
    range: TelemetryRange,
    telemetry: PlaybackTelemetrySummary?,
    error: UiText?,
    onRange: (TelemetryRange) -> Unit,
) {
    item(key = "telemetry-header") { SectionHeader(title = stringResource(R.string.admin_section_playback)) }
    item(key = "telemetry-range") {
        LazyRow(
            contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        ) {
            items(TelemetryRange.entries, key = { it.name }) { option ->
                FilterChip(
                    selected = option == range,
                    onClick = { onRange(option) },
                    label = { Text(option.label.asString()) },
                )
            }
        }
    }

    when {
        error != null -> {
            item(key = "telemetry-error") {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.admin_telemetry_unavailable)) },
                    supportingContent = { Text(error.asString()) },
                )
            }
        }

        telemetry == null -> {
            item(key = "telemetry-loading") {
                LinearProgressIndicator(
                    modifier =
                        Modifier
                            .fillMaxWidth()
                            .padding(BeamSpacing.Medium),
                )
            }
        }

        else -> {
            telemetryContent(telemetry)
        }
    }
}

private fun LazyListScope.telemetryContent(telemetry: PlaybackTelemetrySummary) {
    if (!telemetry.enabled) {
        item(key = "telemetry-off") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.admin_telemetry_off)) },
                supportingContent = { Text(stringResource(R.string.admin_telemetry_off_body)) },
            )
        }
    }

    item(key = "telemetry-totals") {
        Row(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = BeamSpacing.Medium, vertical = BeamSpacing.Small),
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        ) {
            TelemetryStat(
                stringResource(R.string.admin_telemetry_started),
                telemetry.started.toString(),
                Modifier.weight(1f),
            )
            TelemetryStat(
                stringResource(R.string.admin_telemetry_failed),
                uiText(
                    R.string.admin_telemetry_failed_value,
                    telemetry.failed.toLong(),
                    percent(failureRate(telemetry.started, telemetry.failed)),
                ).asString(),
                Modifier.weight(1f),
            )
            TelemetryStat(
                stringResource(R.string.admin_telemetry_stalls),
                telemetry.rebuffers.toString(),
                Modifier.weight(1f),
            )
            TelemetryStat(
                stringResource(R.string.admin_telemetry_switches),
                telemetry.sourceSwitches.toString(),
                Modifier.weight(1f),
            )
        }
    }
    item(key = "telemetry-days") {
        val retention = telemetry.retentionDays.coerceAtMost(Int.MAX_VALUE.toUInt()).toInt()
        Text(
            text =
                pluralStringResource(
                    R.plurals.admin_telemetry_window,
                    retention,
                    telemetry.from,
                    telemetry.to,
                    retention,
                ),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = BeamSpacing.Medium),
        )
    }

    failureRates("video", R.string.admin_telemetry_by_video_codec, telemetry.byVideoCodec) { it }
    failureRates("audio", R.string.admin_telemetry_by_audio_codec, telemetry.byAudioCodec) { it }
    failureRates("client", R.string.admin_telemetry_by_client, telemetry.byClient) { stringResource(clientLabel(it)) }

    item(key = "telemetry-rebuffers-header") {
        SectionHeader(title = stringResource(R.string.admin_telemetry_stalls_by_length))
    }
    item(key = "telemetry-rebuffers") { RebufferHistogram(telemetry.rebufferHistogram) }

    item(key = "telemetry-switches-header") {
        SectionHeader(title = stringResource(R.string.admin_telemetry_source_switches))
    }
    if (telemetry.switches.isEmpty()) {
        item(key = "telemetry-switches-empty") {
            ListItem(headlineContent = { Text(stringResource(R.string.admin_telemetry_no_switches)) })
        }
    } else {
        items(
            telemetry.switches,
            key = { "switch-${it.clientKind}-${it.trigger}-${it.fromHeightClass}-${it.toHeightClass}" },
        ) { row -> SwitchRow(row) }
    }
}

private fun LazyListScope.failureRates(
    key: String,
    @StringRes title: Int,
    rows: List<FailureRateRow>,
    label: @Composable (String) -> String,
) {
    item(key = "telemetry-$key-header") { SectionHeader(title = stringResource(title)) }
    if (rows.isEmpty()) {
        item(key = "telemetry-$key-empty") {
            ListItem(headlineContent = { Text(stringResource(R.string.admin_telemetry_no_playback)) })
        }
        return
    }
    items(rows, key = { "telemetry-$key-${it.label}" }) { row ->
        ListItem(
            headlineContent = { Text(label(row.label)) },
            supportingContent = {
                Column {
                    Text(
                        pluralStringResource(
                            R.plurals.admin_telemetry_failed_to_start,
                            row.failed.asCount(),
                            row.failed.toLong(),
                            (row.started + row.failed).toLong(),
                        ),
                    )
                    LinearProgressIndicator(
                        progress = { row.failureRate.toFloat() },
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .padding(top = BeamSpacing.Tiny),
                    )
                }
            },
            trailingContent = { Text(percent(row.failureRate).asString()) },
        )
    }
}

@Composable
private fun RebufferHistogram(rows: List<RebufferBucketRow>) {
    val largest = rows.maxOfOrNull { it.count }?.takeIf { it > 0uL } ?: 1uL
    Column(
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(horizontal = BeamSpacing.Medium),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
    ) {
        rows.forEach { row ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(bucketLabel(row.bucket)),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.weight(BUCKET_LABEL_WEIGHT),
                )
                LinearProgressIndicator(
                    progress = { row.count.toFloat() / largest.toFloat() },
                    modifier = Modifier.weight(BUCKET_BAR_WEIGHT),
                )
                Text(
                    text = row.count.toString(),
                    style = MaterialTheme.typography.bodySmall,
                    textAlign = TextAlign.End,
                    modifier = Modifier.weight(BUCKET_COUNT_WEIGHT),
                )
            }
        }
    }
}

@Composable
private fun SwitchRow(row: SourceSwitchRow) {
    ListItem(
        headlineContent = {
            Text(
                stringResource(
                    R.string.admin_telemetry_switch,
                    stringResource(heightLabel(row.fromHeightClass)),
                    stringResource(heightLabel(row.toHeightClass)),
                ),
            )
        },
        supportingContent = {
            Text(
                listOf(
                    stringResource(clientLabel(row.clientKind)),
                    when (row.trigger) {
                        SwitchTrigger.MANUAL -> stringResource(R.string.admin_telemetry_switch_manual)
                        SwitchTrigger.AUTO -> stringResource(R.string.admin_telemetry_switch_auto)
                    },
                ).joinMetadata(),
            )
        },
        trailingContent = { Text(row.count.toString()) },
    )
}

@Composable
private fun TelemetryStat(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
) {
    // Read as one, as the dashboard's other stat cards are.
    Card(modifier = modifier.semantics(mergeDescendants = true) {}) {
        Column(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .padding(BeamSpacing.Compact),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(text = value, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }
    }
}

private const val BUCKET_LABEL_WEIGHT = 0.3f
private const val BUCKET_BAR_WEIGHT = 0.55f
private const val BUCKET_COUNT_WEIGHT = 0.15f
