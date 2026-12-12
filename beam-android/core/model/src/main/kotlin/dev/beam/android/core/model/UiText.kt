package dev.beam.android.core.model

/**
 * Text a person will read, held as what it *means* rather than as a string.
 *
 * View models and the layers below them decide what to say but not which
 * language to say it in: that is the configuration's call, made at the moment
 * the text is drawn. So they hand screens one of these, and the UI resolves it
 * against the current resources (`asString()` in `:core:ui`). A string built
 * in a view model would be frozen in whatever locale was active when it was
 * built, and could never be translated at all.
 *
 * Resource ids are plain `Int`s because this module is pure JVM and has no
 * `R` class of its own; the id always comes from an Android module's `R`.
 */
public sealed interface UiText {
    /**
     * Text that is already what to show: the server's own explanation, a
     * title's name, a path. Never UI copy written in this codebase.
     */
    public data class Verbatim(
        val value: String,
    ) : UiText

    /**
     * A string resource, formatted with [args]. An argument that is itself a
     * [UiText] is resolved first, so a message can embed another message.
     */
    public data class Resource(
        val id: Int,
        val args: List<Any> = emptyList(),
    ) : UiText

    /**
     * A plurals resource, chosen by [count] under the current locale's rules
     * and formatted with [args] -- by default the count itself.
     */
    public data class Plural(
        val id: Int,
        val count: Int,
        val args: List<Any> = listOf(count),
    ) : UiText

    /** Several texts read as one, with [separator] between them. */
    public data class Joined(
        val parts: List<UiText>,
        val separator: String = " ",
    ) : UiText
}

/** A string resource with format arguments, as a [UiText]. */
public fun uiText(
    id: Int,
    vararg args: Any,
): UiText = UiText.Resource(id, args.toList())

/** A plurals resource whose only argument is [count], as a [UiText]. */
public fun pluralText(
    id: Int,
    count: Int,
): UiText = UiText.Plural(id, count)

/** Text shown as it is; see [UiText.Verbatim]. */
public fun String.verbatim(): UiText = UiText.Verbatim(this)
