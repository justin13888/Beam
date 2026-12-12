package dev.beam.android.core.ui

import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import uniffi.beam_client_core.resolutionLabel
import java.util.Locale
import kotlin.math.roundToLong

/**
 * Formatting shared by every screen, so a runtime reads the same way in the
 * catalog, on a detail page, and on the lock screen.
 *
 * A label made of words -- a runtime, an episode code, the time left -- is a
 * [UiText], so it is phrased in the viewer's language where it is drawn. The
 * rest are numbers with SI unit symbols (`GB`, `Mbps`) or a clock reading,
 * which read the same in every language this app could be translated into.
 */
public object Format {
    /** `1h 45m`, or `45m` under an hour. Blank for an unknown duration. */
    public fun runtime(minutes: UInt?): UiText {
        val total = minutes?.toInt() ?: return blank
        if (total <= 0) return blank
        val hours = total / 60
        val remaining = total % 60
        return when {
            hours > 0 && remaining > 0 -> uiText(R.string.format_runtime_hours_minutes, hours, remaining)
            hours > 0 -> uiText(R.string.format_runtime_hours, hours)
            else -> uiText(R.string.format_runtime_minutes, remaining)
        }
    }

    /** `1:23:45`, or `23:45` under an hour -- the scrubber and resume label. */
    public fun timecode(seconds: Double): String {
        val total = seconds.coerceAtLeast(0.0).roundToLong()
        val hours = total / 3_600
        val minutes = (total % 3_600) / 60
        val secs = total % 60
        return if (hours > 0) {
            String.format(Locale.US, "%d:%02d:%02d", hours, minutes, secs)
        } else {
            String.format(Locale.US, "%d:%02d", minutes, secs)
        }
    }

    /**
     * `18.0 GB`.
     *
     * Uses decimal units, because that is what a file size is quoted in
     * everywhere a user will compare it -- the server's own UI included.
     */
    public fun fileSize(bytes: ULong): String {
        val value = bytes.toDouble()
        val units = listOf("B", "kB", "MB", "GB", "TB")
        var index = 0
        var scaled = value
        while (scaled >= 1_000 && index < units.lastIndex) {
            scaled /= 1_000
            index++
        }
        return if (index == 0) {
            "$bytes B"
        } else {
            String.format(Locale.US, "%.1f %s", scaled, units[index])
        }
    }

    /** `24.0 Mbps`. Blank when the bit rate is unknown. */
    public fun bitrate(bitsPerSecond: ULong?): String {
        val value = bitsPerSecond?.toDouble() ?: return ""
        if (value <= 0.0) return ""
        return String.format(Locale.US, "%.1f Mbps", value / 1_000_000)
    }

    /**
     * A resolution as people name it: `4K`, `1080p`. Blank when neither
     * dimension is known.
     *
     * The core's rule, shared with every client, which keys on width: a 2.39:1
     * scope rip of a 1080p master is 1920x804, and naming it by its height
     * would call it 720p.
     */
    public fun resolution(
        width: UInt?,
        height: UInt?,
    ): String = resolutionLabel(width, height).orEmpty()

    /** `S2 E4`, the compact episode label used on tiles. */
    public fun episodeCode(
        season: UInt,
        episode: UInt,
    ): UiText = uiText(R.string.format_episode_code, season.toLong(), episode.toLong())

    /** `24m left`, shown on a partially-watched tile. */
    public fun remaining(
        positionSecs: Double,
        durationSecs: Double?,
    ): UiText {
        val duration = durationSecs ?: return blank
        val left = (duration - positionSecs).coerceAtLeast(0.0)
        val minutes = (left / 60).roundToLong()
        return if (minutes <= 0) {
            uiText(R.string.format_nearly_finished)
        } else {
            uiText(R.string.format_remaining_minutes, minutes)
        }
    }

    /** What a label with nothing to say resolves to. */
    private val blank: UiText = UiText.Verbatim("")
}
