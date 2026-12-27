package dev.beam.android.core.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusRestorer
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.Role
import dev.beam.android.core.designsystem.BeamShapeDefaults
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.LocalIsTelevision
import java.util.UUID

// Where a television's remote is on the screen. A phone has none of this: a
// finger goes wherever it likes, so every modifier here does nothing there.

/** How often the viewer has pressed an arrow key, which is what says they have moved on. */
internal class RemoteMoves {
    var count: Int = 0
}

private val LocalRemoteMoves: ProvidableCompositionLocal<RemoteMoves> = staticCompositionLocalOf { RemoteMoves() }

/**
 * Follows the remote through [content], for [EntryFocus] to know whether the
 * viewer moved while a screen was loading.
 *
 * @param content is given the modifier that sees the keys, and must put it on
 *   the layout holding everything the remote can reach.
 */
@Composable
public fun ProvideRemoteFocus(content: @Composable (Modifier) -> Unit) {
    val moves = remember { RemoteMoves() }
    CompositionLocalProvider(LocalRemoteMoves provides moves) {
        content(
            Modifier.onPreviewKeyEvent { event ->
                if (event.type == KeyEventType.KeyDown && event.key in ArrowKeys) moves.count++
                false
            },
        )
    }
}

private val ArrowKeys = setOf(Key.DirectionUp, Key.DirectionDown, Key.DirectionLeft, Key.DirectionRight)

/** What the remote was last on in one screen, by the name [remotePlace] gave it. */
internal class RemotePlace(
    private val last: MutableState<String?>,
) {
    /** What to come back to, once a screen that was left shows it again. */
    var returnTo: FocusRequester? = null
        private set

    fun shown(
        name: String,
        requester: FocusRequester,
    ) {
        if (last.value == name) returnTo = requester
    }

    fun gone(requester: FocusRequester) {
        if (returnTo === requester) returnTo = null
    }

    fun focused(name: String) {
        last.value = name
    }
}

private val LocalRemotePlace: ProvidableCompositionLocal<RemotePlace?> = staticCompositionLocalOf { null }

/**
 * Keeps what the remote was last on in the screen [content] draws, for as long
 * as that screen's saved state is kept: going back to it, the remote is where
 * it was. Every screen on a back stack needs one of its own.
 *
 * A `focusRestorer` does not do this. It notes the focused child as focus
 * leaves its group, and a screen that is navigated away from is disposed with
 * the focus still in it.
 */
@Composable
public fun KeepRemotePlace(content: @Composable () -> Unit) {
    val last = rememberSaveable { mutableStateOf<String?>(null) }
    val place = remember(last) { RemotePlace(last) }
    CompositionLocalProvider(LocalRemotePlace provides place, content = content)
}

/**
 * On a television, marks something that opens another screen as somewhere the
 * remote comes back to. Goes before the modifier that makes it clickable.
 */
@Composable
public fun Modifier.remotePlace(): Modifier {
    val place = LocalRemotePlace.current
    if (!LocalIsTelevision.current || place == null) return this
    val name = rememberSaveable { UUID.randomUUID().toString() }
    val requester = remember { FocusRequester() }
    DisposableEffect(place, name) {
        place.shown(name, requester)
        onDispose { place.gone(requester) }
    }
    return focusRequester(requester).onFocusChanged { if (it.isFocused) place.focused(name) }
}

/** Whether a screen has put the remote on its content yet; see [entryFocus]. */
public class EntryFocus internal constructor(
    private val moves: RemoteMoves,
) {
    private val movesWhenOpened = moves.count
    private var isPlaced = false

    /** Runs [place] unless the remote is already where it belongs. [place] answers whether there was anything to be on. */
    internal fun place(place: () -> Boolean) {
        if (!isPlaced && moves.count == movesWhenOpened) isPlaced = place()
    }
}

/** Remembered by a screen for as long as it is shown, and handed to whichever [entryFocus] its state calls for. */
@Composable
public fun rememberEntryFocus(): EntryFocus {
    val moves = LocalRemoteMoves.current
    return remember(moves) { EntryFocus(moves) }
}

/**
 * On a television, puts the remote on this content when it first appears: on
 * the [remotePlace] the viewer left the screen from, and otherwise on
 * [fallback] or the first thing they can act on.
 *
 * Once for each time the screen is opened, and not at all if the viewer
 * pressed an arrow while it was loading: they are on their way somewhere, and
 * the remote must not be taken from them.
 */
@Composable
public fun Modifier.entryFocus(
    entry: EntryFocus,
    fallback: FocusRequester = FocusRequester.Default,
): Modifier {
    if (!LocalIsTelevision.current) return this
    val content = remember { FocusRequester() }
    val left = LocalRemotePlace.current
    LaunchedEffect(entry) {
        // A list has no items to be on until it has been laid out.
        withFrameNanos { }
        entry.place { left?.returnTo?.requestFocus() == true || content.requestFocus() }
    }
    return focusRequester(content).focusRestorer(fallback).focusGroup()
}

/**
 * On a television, makes a row one stop on the way up or down the screen, which
 * the remote comes back to where it left it.
 */
@Composable
public fun Modifier.remoteRow(): Modifier = if (LocalIsTelevision.current) focusRestorer().focusGroup() else this

/**
 * On a television, stops the remote at something there is only to read. A
 * screen scrolls to what the remote is on, so text below the last button
 * could otherwise never be brought into view.
 */
@Composable
public fun Modifier.remoteStop(): Modifier {
    if (!LocalIsTelevision.current) return this
    val interactions = remember { MutableInteractionSource() }
    return indication(interactions, ripple()).focusable(interactionSource = interactions)
}

/**
 * Makes a catalog tile clickable. On a television its focus ring follows the
 * artwork's corners, and the tile leaves the ring room.
 */
@Composable
internal fun Modifier.tileClickable(onClick: () -> Unit): Modifier =
    if (LocalIsTelevision.current) {
        remotePlace().clip(BeamShapeDefaults.Artwork).clickable(
            interactionSource = null,
            indication = ripple(focusRingShape = BeamShapeDefaults.Artwork),
            role = Role.Button,
            onClick = onClick,
        )
    } else {
        clickable(role = Role.Button, onClick = onClick)
    }

/** The room a tile leaves around itself: under its text, and on a television inside its focus ring. */
@Composable
internal fun tilePadding(): PaddingValues =
    if (LocalIsTelevision.current) PaddingValues(BeamSpacing.Small) else PaddingValues(bottom = BeamSpacing.Small)
