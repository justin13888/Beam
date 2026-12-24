package dev.beam.android.core.ui

import android.content.res.Resources
import android.text.BidiFormatter
import android.text.TextDirectionHeuristics
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.platform.LocalResources
import dev.beam.android.core.model.UiText

/**
 * Resolve this text against [resources], in whatever locale they carry.
 *
 * The one place a [UiText] becomes a string, so a screen, a notification and
 * a widget all phrase the same message the same way.
 *
 * In a right-to-left locale the whole text is drawn in its own order, which
 * is its template's and not the locale's: a message with no translation there
 * is still an English sentence, and ends with its full stop. An argument that
 * reads the other way from the sentence around it stays whole within it. In a
 * left-to-right locale nothing is added.
 */
public fun UiText.resolve(resources: Resources): String {
    val bidi = resources.bidiFormatter()
    val phrase = phrase(resources)
    return if (bidi.isRtlContext) phrase.within(bidi) else phrase.text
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
    val bidi = resources.bidiFormatter()
    // Filtered first: an empty part would come back wrapped, and so not empty.
    return filter { it.isNotEmpty() }.joinToString(METADATA_SEPARATOR) { bidi.unicodeWrap(it) }
}

/** [joinMetadata] in the current composition's locale. */
@Composable
@ReadOnlyComposable
public fun List<String>.joinMetadata(): String = joinMetadata(LocalResources.current)

/** What parts a metadata line; a [UiText.Joined] with it is one too. */
private const val METADATA_SEPARATOR = " · "

/** A text and the direction it reads in, not yet marked for what it is put in. */
private class Phrase(
    val text: String,
    val isRtl: Boolean,
) {
    /**
     * This phrase, marked so that a text of [bidi]'s direction leaves its order
     * alone. By line, because a direction mark's effect ends with its line.
     */
    fun within(bidi: BidiFormatter): String {
        val direction = if (isRtl) TextDirectionHeuristics.RTL else TextDirectionHeuristics.LTR
        return text.split('\n').joinToString("\n") { line ->
            // An empty line would come back wrapped, and so not empty.
            if (line.isEmpty()) line else bidi.unicodeWrap(line, direction)
        }
    }
}

private fun String.asPhrase(): Phrase = Phrase(this, TextDirectionHeuristics.FIRSTSTRONG_LTR.isRtl(this, 0, length))

private fun UiText.phrase(resources: Resources): Phrase =
    when (this) {
        is UiText.Verbatim -> {
            value.asPhrase()
        }

        is UiText.Resource -> {
            val template = resources.getString(id)
            if (args.isEmpty()) {
                Phrase(template, readsRightToLeft(template, args))
            } else {
                fill(template, args, resources) { resources.getString(id, *it) }
            }
        }

        is UiText.Plural -> {
            fill(resources.getQuantityText(id, count).toString(), args, resources) {
                resources.getQuantityString(id, count, *it)
            }
        }

        is UiText.Joined -> {
            if (separator == METADATA_SEPARATOR) {
                // Separate values, laid out in the locale's order.
                Phrase(
                    parts.map { it.resolve(resources) }.joinMetadata(resources),
                    isRtl = resources.bidiFormatter().isRtlContext,
                )
            } else {
                // Running text, which reads on in the order it starts in.
                val phrases = parts.map { it.phrase(resources) }.filter { it.text.isNotEmpty() }
                val isRtl = phrases.firstOrNull()?.isRtl ?: false
                Phrase(phrases.joinToString(separator) { it.embeddedIn(isRtl, resources) }, isRtl)
            }
        }
    }

/** [template] filled with [args] by [format], each argument whole within it. */
private fun fill(
    template: String,
    args: List<Any>,
    resources: Resources,
    format: (Array<Any>) -> String,
): Phrase {
    val phrased =
        args.map { argument ->
            when (argument) {
                is UiText -> argument.phrase(resources)
                is String -> argument.asPhrase()
                else -> argument
            }
        }
    val isRtl = readsRightToLeft(template, phrased)
    val filled = phrased.map { if (it is Phrase) it.embeddedIn(isRtl, resources) else it }
    return Phrase(format(filled.toTypedArray()), isRtl)
}

/** This phrase as part of a text that reads right to left if [isRtl]. */
private fun Phrase.embeddedIn(
    isRtl: Boolean,
    resources: Resources,
): String = if (resources.bidiFormatter().isRtlContext) within(BidiFormatter.getInstance(isRtl)) else text

/**
 * Whether [template] is written right to left, whatever it is filled with: a
 * translation may open with a Latin name or an argument. One with no words of
 * its own, "%1$s (%2$d)", reads as its first text argument does.
 */
private fun readsRightToLeft(
    template: String,
    args: List<Any>,
): Boolean {
    val words = template.replace(FORMAT_SPECIFIER, "")
    return when {
        TextDirectionHeuristics.ANYRTL_LTR.isRtl(words, 0, words.length) -> true
        words.any(Char::isLetter) -> false
        else -> args.firstNotNullOfOrNull { it as? Phrase }?.isRtl ?: false
    }
}

/** What `String.format` replaces, whose letters are not the template's words. */
private val FORMAT_SPECIFIER = Regex("%[^a-zA-Z%]*[a-zA-Z%]")

private fun Resources.bidiFormatter(): BidiFormatter = BidiFormatter.getInstance(configuration.locales[0])
