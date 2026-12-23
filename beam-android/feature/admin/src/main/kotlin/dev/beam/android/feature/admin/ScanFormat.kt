package dev.beam.android.feature.admin

import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.pluralText
import dev.beam.android.core.model.uiText
import uniffi.beam_client_core.ScanJob
import uniffi.beam_client_core.ScanJobState

/**
 * A library's latest scan, in a line: where it is and what it has done.
 *
 * Counts that are zero are left out, so a quiet rescan reads "Scanned · no
 * changes" rather than a row of zeroes.
 */
internal fun scanSummary(scan: ScanJob): UiText =
    when (scan.state) {
        ScanJobState.QUEUED -> {
            uiText(R.string.admin_scan_queued)
        }

        ScanJobState.RUNNING -> {
            scan.totalCount
                ?.let { total -> uiText(R.string.admin_scan_running_of, scan.processedCount.toLong(), total.toLong()) }
                ?: uiText(R.string.admin_scan_running_so_far, scan.processedCount.toLong())
        }

        ScanJobState.SUCCEEDED -> {
            val changes =
                listOfNotNull(
                    scan.addedCount.takeIf { it > 0uL }?.let { pluralText(R.plurals.admin_scan_added, it.asCount()) },
                    scan.changedCount.takeIf { it > 0uL }?.let {
                        pluralText(
                            R.plurals.admin_scan_changed,
                            it.asCount(),
                        )
                    },
                    scan.missingCount.takeIf { it > 0uL }?.let {
                        pluralText(
                            R.plurals.admin_scan_missing,
                            it.asCount(),
                        )
                    },
                    scan.failedCount.takeIf { it > 0uL }?.let {
                        pluralText(
                            R.plurals.admin_scan_failed_count,
                            it.asCount(),
                        )
                    },
                )
            uiText(
                R.string.admin_scan_succeeded,
                UiText.Joined(changes.ifEmpty { listOf(uiText(R.string.admin_scan_no_changes)) }, separator = ", "),
            )
        }

        ScanJobState.FAILED -> {
            scan.failure
                ?.takeIf { it.isNotBlank() }
                ?.let { reason -> uiText(R.string.admin_scan_failed_reason, reason) }
                ?: uiText(R.string.admin_scan_failed)
        }
    }

/** How far a running scan is, once its walk has counted the files. */
internal fun ScanJob.scanFraction(): Float? {
    val total = totalCount ?: return null
    if (total == 0uL) return null
    return (processedCount.toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f)
}

/** A count for a plurals resource, saturated rather than wrapped past `Int.MAX_VALUE`. */
internal fun ULong.asCount(): Int = coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
