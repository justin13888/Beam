package dev.beam.android.feature.admin

import dev.beam.android.core.model.UiText

/**
 * The text a message opens with: the message itself, or the first part of a
 * joined one. A failure message names what was not done first and the core's
 * reason after it, and the reason is the core's to word.
 */
internal val UiText.lead: UiText
    get() = (this as? UiText.Joined)?.parts?.firstOrNull() ?: this
