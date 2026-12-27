package dev.beam.android.core.ui

import android.app.Application
import android.content.pm.PackageManager
import android.graphics.Insets
import android.view.View
import android.view.WindowInsets
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.LayoutDirection
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import dev.beam.android.core.testing.setScreen
import kotlinx.coroutines.awaitCancellation
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** Where the remote goes on a television as a screen loads, and what a text field does with it. */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
class RemoteFocusTest {
    @get:Rule
    val compose = createComposeRule()

    private var isLoaded by mutableStateOf(false)

    @Before
    fun setUp() {
        val application = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(application.packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
    }

    @Test
    fun `content takes the remote when it loads`() {
        compose.setScreen { LoadingBesideTabs() }
        compose.onNodeWithText("First tab").requestFocus()

        isLoaded = true
        compose.waitForIdle()

        compose.onNodeWithText("Title").assertIsFocused()
    }

    @Test
    fun `content leaves the remote with a viewer who moved while it loaded`() {
        compose.setScreen { LoadingBesideTabs() }
        compose.onNodeWithText("First tab").requestFocus()
        press(Key.DirectionDown)

        isLoaded = true
        compose.waitForIdle()

        compose.onNodeWithText("Second tab").assertIsFocused()
    }

    @Test
    fun `content that comes back leaves the remote where the viewer has it`() {
        compose.setScreen { LoadingBesideTabs() }
        isLoaded = true
        compose.waitForIdle()
        isLoaded = false
        compose.waitForIdle()
        compose.onNodeWithText("First tab").requestFocus()

        isLoaded = true
        compose.waitForIdle()

        compose.onNodeWithText("First tab").assertIsFocused()
    }

    @OptIn(ExperimentalComposeUiApi::class)
    @Test
    fun `a field opens the keyboard for the centre button and not for passing through`() {
        var sessions = 0
        compose.setScreen {
            InterceptPlatformTextInput({ _, _ ->
                sessions++
                awaitCancellation()
            }) {
                RemoteTextInput { modifier -> OutlinedTextField(value = "", onValueChange = {}, modifier = modifier) }
            }
        }

        compose.onNode(hasSetTextAction()).requestFocus()
        compose.waitForIdle()
        assertEquals("keyboards opened by the remote passing through", 0, sessions)

        press(Key.DirectionCenter)
        assertEquals("keyboards opened by the centre button", 1, sessions)
    }

    @Test
    fun `a button in the field is one press along, does its own work, and is one press back`() {
        var clears = 0
        compose.setScreen { ClearableField { clears++ } }
        compose.onNode(hasSetTextAction()).requestFocus()

        press(Key.DirectionRight)
        compose.onNodeWithText("Clear").assertIsFocused()
        press(Key.DirectionCenter)
        assertEquals(1, clears)

        press(Key.DirectionLeft)
        compose.onNode(hasSetTextAction()).assertIsFocused()
    }

    @Test
    fun `right to left, the button in the field is to the left`() {
        compose.setScreen {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Rtl) { ClearableField {} }
        }
        compose.onNode(hasSetTextAction()).requestFocus()

        press(Key.DirectionLeft)
        compose.onNodeWithText("Clear").assertIsFocused()
        press(Key.DirectionRight)
        compose.onNode(hasSetTextAction()).assertIsFocused()
    }

    @Test
    fun `an arrow stays in the text while the keyboard is up`() {
        lateinit var view: View
        compose.setScreen {
            view = LocalView.current
            ClearableField {}
        }
        compose.onNode(hasSetTextAction()).requestFocus()
        compose.runOnIdle {
            val keyboard =
                WindowInsets
                    .Builder()
                    .setInsets(WindowInsets.Type.ime(), Insets.of(0, 0, 0, 400))
                    .setVisible(WindowInsets.Type.ime(), true)
                    .build()
            view.rootView.dispatchApplyWindowInsets(keyboard)
        }

        press(Key.DirectionRight)

        compose.onNode(hasSetTextAction()).assertIsFocused()
    }

    @Composable
    private fun ClearableField(onClear: () -> Unit) {
        RemoteTextInput { modifier ->
            OutlinedTextField(
                value = "arr",
                onValueChange = {},
                trailingIcon = { Button(onClick = onClear) { Text("Clear") } },
                modifier = modifier,
            )
        }
    }

    @Composable
    private fun LoadingBesideTabs() {
        ProvideRemoteFocus { followed ->
            Column(followed) {
                Button(onClick = {}) { Text("First tab") }
                Button(onClick = {}) { Text("Second tab") }
                val entry = rememberEntryFocus()
                if (isLoaded) Column(Modifier.entryFocus(entry)) { Button(onClick = {}) { Text("Title") } }
            }
        }
    }

    private fun press(key: Key) {
        compose.onRoot().performKeyInput { pressKey(key) }
        compose.waitForIdle()
    }
}
