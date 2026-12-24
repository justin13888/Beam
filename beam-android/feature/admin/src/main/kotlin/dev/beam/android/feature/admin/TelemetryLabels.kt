package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import uniffi.beam_client_core.RebufferBucket
import kotlin.math.roundToInt

// The words and figures the playback telemetry section shows: the server's
// names for clients, resolutions and stall buckets, put into words a person
// reads, and the failure rate it states as a percentage.

/** `failed / (started + failed)`, or zero with nothing attempted. */
internal fun failureRate(
    started: ULong,
    failed: ULong,
): Double {
    val attempts = started + failed
    return if (attempts == 0uL) 0.0 else failed.toDouble() / attempts.toDouble()
}

/** A rate from 0 to 1 as a whole percentage. */
internal fun percent(rate: Double): UiText = uiText(R.string.admin_percent, (rate * PERCENT).roundToInt())

/**
 * How many playbacks failed and at what rate, "4 · 12%". Joined as metadata
 * rather than written as one string: in Arabic digits, a lone separator between
 * two numbers would let them swap places and leave the percent sign behind.
 */
internal fun failedValue(
    started: ULong,
    failed: ULong,
): UiText =
    UiText.Joined(
        listOf(
            uiText(R.string.admin_telemetry_failed_count, failed.toLong()),
            percent(failureRate(started, failed)),
        ),
        separator = " · ",
    )

/** The server's client-kind names, for a person. */
@StringRes
internal fun clientLabel(kind: String): Int =
    when (kind) {
        "android" -> R.string.admin_client_android
        "android_tv" -> R.string.admin_client_android_tv
        "apple_ios" -> R.string.admin_client_apple_ios
        "apple_tvos" -> R.string.admin_client_apple_tvos
        "apple_macos" -> R.string.admin_client_apple_macos
        "web_chromium" -> R.string.admin_client_web_chromium
        "web_firefox" -> R.string.admin_client_web_firefox
        "web_safari" -> R.string.admin_client_web_safari
        "web_other" -> R.string.admin_client_web_other
        else -> R.string.admin_client_other
    }

/** The server's resolution classes, for a person. */
@StringRes
internal fun heightLabel(heightClass: String): Int =
    when (heightClass) {
        "sd" -> R.string.admin_height_sd
        "hd" -> R.string.admin_height_hd
        "fhd" -> R.string.admin_height_fhd
        "uhd" -> R.string.admin_height_uhd
        else -> R.string.admin_height_unknown
    }

/** A rebuffer histogram bucket, for a person. */
@StringRes
internal fun bucketLabel(bucket: RebufferBucket): Int =
    when (bucket) {
        RebufferBucket.UNDER1_SECS -> R.string.admin_rebuffer_under_1
        RebufferBucket.FROM1_TO3_SECS -> R.string.admin_rebuffer_1_to_3
        RebufferBucket.FROM3_TO10_SECS -> R.string.admin_rebuffer_3_to_10
        RebufferBucket.FROM10_TO30_SECS -> R.string.admin_rebuffer_10_to_30
        RebufferBucket.AT_LEAST30_SECS -> R.string.admin_rebuffer_at_least_30
    }

private const val PERCENT = 100
