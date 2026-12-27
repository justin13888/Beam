package dev.beam.android.core.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import dev.beam.android.core.designsystem.LocalIsTelevision
import kotlinx.coroutines.flow.first

/**
 * Holds a text field's keyboard back on a television until the viewer presses
 * the remote's centre button on the field.
 *
 * A text field opens the keyboard as soon as it has focus, which on a phone is
 * a tap on it. A remote passes through a field on its way to something else,
 * and a television's keyboard covers half the screen and takes the arrow keys.
 *
 * Up and down always leave the field. Compose lets them only from a remote it
 * takes for a D-pad, and the television's own, passed on over HDMI, is not one:
 * its arrows would move the cursor in a one-line field and never get out.
 *
 * @param content the text field, which must take the modifier it is given.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
public fun RemoteTextInput(content: @Composable (Modifier) -> Unit) {
    if (!LocalIsTelevision.current) {
        content(Modifier)
        return
    }
    var isTyping by remember { mutableStateOf(false) }
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = LocalFocusManager.current
    val untilTyping =
        remember {
            PlatformTextInputInterceptor { request, next ->
                snapshotFlow { isTyping }.first { it }
                next.startInputMethod(request)
            }
        }
    LaunchedEffect(isTyping) {
        if (isTyping) {
            // The keyboard opens for the field only once the input it was
            // held back from has started.
            withFrameNanos { }
            keyboard?.show()
        }
    }
    InterceptPlatformTextInput(untilTyping) {
        content(
            Modifier
                .onFocusChanged { if (!it.hasFocus) isTyping = false }
                .onPreviewKeyEvent { event ->
                    val way = Ways[event.key]
                    if (way != null) {
                        return@onPreviewKeyEvent event.type == KeyEventType.KeyDown && focus.moveFocus(way)
                    }
                    if (event.key != Key.DirectionCenter) return@onPreviewKeyEvent false
                    // Already typing is a keyboard the viewer has closed.
                    if (event.type == KeyEventType.KeyDown) {
                        if (isTyping) {
                            keyboard?.show()
                        } else {
                            isTyping = true
                        }
                    }
                    true
                },
        )
    }
}

private val Ways = mapOf(Key.DirectionUp to FocusDirection.Up, Key.DirectionDown to FocusDirection.Down)
