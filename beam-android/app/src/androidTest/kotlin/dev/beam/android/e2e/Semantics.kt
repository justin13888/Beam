package dev.beam.android.e2e

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher

/** Dex's user codes: two groups of four, as `ABCD-EFGH`. */
internal val USER_CODE: Regex = Regex("[A-Z0-9]{4}-[A-Z0-9]{4}")

/** A text that is a device sign-in's user code. */
internal val UserCode: SemanticsMatcher =
    SemanticsMatcher("a device sign-in code") { node ->
        node.config.getOrNull(SemanticsProperties.Text)?.any { USER_CODE.matches(it.text) } == true
    }

/** `1:04` or `1:02:03`, in seconds. */
internal fun parseTimecode(timecode: String): Long =
    timecode
        .split(':')
        .map { it.trim().toLong() }
        .fold(0L) { total, part -> total * SECONDS_PER_MINUTE + part }

private const val SECONDS_PER_MINUTE = 60L
