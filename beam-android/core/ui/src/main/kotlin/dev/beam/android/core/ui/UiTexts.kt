package dev.beam.android.core.ui

import android.content.res.Resources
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
            parts.map { it.resolve(resources) }.filter { it.isNotEmpty() }.joinToString(separator)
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

private fun resolveArgs(
    args: List<Any>,
    resources: Resources,
): Array<Any> =
    args
        .map { argument -> if (argument is UiText) argument.resolve(resources) else argument }
        .toTypedArray()
