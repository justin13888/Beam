package dev.beam.android.core.ui

import android.content.res.Resources
import android.text.BidiFormatter
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.platform.LocalResources
import dev.beam.android.core.model.UiText

/**
 * Resolve this text against [resources], in whatever locale they carry.
 *
 * The one place a [UiText] becomes a string, so a screen, a notification and
 * a widget all phrase the same message the same way.
 */
public fun UiText.resolve(resources: Resources): String =
    when (this) {
        is UiText.Verbatim -> {
            value
        }

        is UiText.Resource -> {
            if (args.isEmpty()) {
                resources.getString(id)
            } else {
                resources.getString(id, *resolveArgs(args, resources))
            }
        }

        is UiText.Plural -> {
            resources.getQuantityString(id, count, *resolveArgs(args, resources))
        }

        is UiText.Joined -> {
            val texts = parts.map { it.resolve(resources) }
            if (separator == METADATA_SEPARATOR) {
                texts.joinMetadata(resources)
            } else {
                texts.filter { it.isNotEmpty() }.joinToString(separator)
            }
        }
    }

/**
 * This text as the current composition should show it.
 *
 * Reads [LocalResources], so a locale change recomposes whatever shows it.
 */
@Composable
@ReadOnlyComposable
public fun UiText.asString(): String = resolve(LocalResources.current)

/**
 * These parts as one line of metadata, "1080p · HEVC · 4.2 GB", leaving out
 * the empty ones.
 *
 * Each part keeps its own reading order. Without that, a right-to-left locale
 * orders the line as one run of text, and a Latin name beside a date lands in
 * the middle of the date. Where every part already reads in the locale's
 * direction, nothing is added to it.
 */
public fun List<String>.joinMetadata(resources: Resources): String {
    val bidi = BidiFormatter.getInstance(resources.configuration.locales[0])
    // Filtered first: an empty part would come back wrapped, and so not empty.
    return filter { it.isNotEmpty() }.joinToString(METADATA_SEPARATOR) { bidi.unicodeWrap(it) }
}

/** [joinMetadata] in the current composition's locale. */
@Composable
@ReadOnlyComposable
public fun List<String>.joinMetadata(): String = joinMetadata(LocalResources.current)

/** What parts a metadata line; a [UiText.Joined] with it is one too. */
private const val METADATA_SEPARATOR = " · "

private fun resolveArgs(
    args: List<Any>,
    resources: Resources,
): Array<Any> =
    args
        .map { argument -> if (argument is UiText) argument.resolve(resources) else argument }
        .toTypedArray()
