package dev.beam.android.core.designsystem

import android.content.pm.ApplicationInfo
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The direction [BeamTheme] draws text in, read from the laid-out text. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w400dp-h800dp-mdpi")
class TextDirectionTest {
    @get:Rule
    val composeRule = createComposeRule()

    /**
     * Each text's layout as drawn. The one a text reports through its semantics
     * is measured again without the layout direction, so it says nothing here.
     */
    private val layouts = mutableMapOf<String, TextLayoutResult>()

    @Test
    fun `an English sentence ends with its full stop in a right-to-left layout, in every style`() {
        val names = mutableSetOf<String>()
        setContent(LayoutDirection.Rtl) {
            Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                styles().forEach { (name, style) ->
                    names += name
                    MeasuredText("$name.", Modifier.fillMaxWidth(), style)
                }
            }
        }

        assertTrue(names.isNotEmpty())
        names.forEach { name ->
            val layout = layoutOf("$name.")
            assertTrue("$name draws its full stop first", layout.left(name.length) > layout.left(0))
        }
    }

    @Test
    fun `an English sentence stays at the start of a right-to-left layout`() {
        setContent(LayoutDirection.Rtl) { MeasuredText(SENTENCE, modifier = Modifier.fillMaxWidth()) }

        assertAtRight(layoutOf(SENTENCE))
    }

    @Test
    fun `an Arabic title keeps its place in an English sentence`() {
        val text = "Match to $ARABIC?"
        setContent(LayoutDirection.Rtl) { MeasuredText(text, modifier = Modifier.fillMaxWidth()) }

        val layout = layoutOf(text)
        assertTrue(layout.left(0) < layout.left(text.indexOf(ARABIC)))
        assertTrue(layout.left(text.indexOf(ARABIC)) < layout.left(text.lastIndex))
    }

    @Test
    fun `Arabic text and text with no letters follow a right-to-left layout`() {
        val texts = listOf(ARABIC, "12 - 34", "•••")
        setContent(LayoutDirection.Rtl) {
            Column { texts.forEach { MeasuredText(it, modifier = Modifier.fillMaxWidth()) } }
        }

        texts.forEach {
            val layout = layoutOf(it)
            assertEquals(it, ResolvedTextDirection.Rtl, layout.getParagraphDirection(0))
            assertAtRight(layout)
        }
    }

    @Test
    fun `every text follows a left-to-right layout`() {
        val texts = listOf(SENTENCE, ARABIC, "12 - 34")
        setContent(LayoutDirection.Ltr) {
            Column { texts.forEach { MeasuredText(it, modifier = Modifier.fillMaxWidth()) } }
        }

        texts.forEach {
            val layout = layoutOf(it)
            assertEquals(it, ResolvedTextDirection.Ltr, layout.getParagraphDirection(0))
            assertEquals(it, 0f, layout.getLineLeft(0), TOLERANCE)
        }
    }

    @Test
    fun `centred copy stays centred in a right-to-left layout`() {
        setContent(LayoutDirection.Rtl) {
            MeasuredText(SENTENCE, Modifier.fillMaxWidth(), BeamTextStyles.EmptyStateBody)
        }

        val layout = layoutOf(SENTENCE)
        assertEquals(layout.size.width - layout.getLineRight(0), layout.getLineLeft(0), 1f)
    }

    /**
     * The theme's alignment reaches every label a component draws, so each is
     * compared with where the same right-to-left layout puts it without one.
     * The app is marked as supporting right-to-left layouts, as Beam's manifest
     * marks it: without that, a dialog's window is laid out left to right.
     */
    @Test
    fun `component labels stay where the layout alone puts them`() {
        var typography by mutableStateOf(BeamTypography)
        composeRule.setContent {
            val app = LocalContext.current.applicationInfo
            app.flags = app.flags or ApplicationInfo.FLAG_SUPPORTS_RTL
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Rtl) {
                MaterialTheme(typography = typography) { Components { MeasuredText(it) } }
            }
        }

        fun placed(): Map<String, List<Float>> {
            composeRule.waitForIdle()
            return layouts.mapValues { (label, layout) ->
                val left =
                    composeRule
                        .onNodeWithText(label, useUnmergedTree = true)
                        .fetchSemanticsNode()
                        .positionInWindow.x
                (0 until layout.lineCount).flatMap {
                    listOf(left + layout.getLineLeft(it), left + layout.getLineRight(it))
                }
            }
        }

        val before = placed()
        layouts.forEach { (label, layout) ->
            assertEquals(label, ResolvedTextDirection.Rtl, layout.getParagraphDirection(0))
        }
        layouts.clear()
        typography = BeamRtlTypography
        val after = placed()

        assertEquals(COMPONENT_LABELS, before.size)
        assertEquals(before.keys, after.keys)
        before.forEach { (label, lines) ->
            assertArrayEquals(label, lines.toFloatArray(), after.getValue(label).toFloatArray(), TOLERANCE)
        }
    }

    private fun setContent(
        direction: LayoutDirection,
        content: @Composable () -> Unit,
    ) {
        composeRule.setContent {
            CompositionLocalProvider(LocalLayoutDirection provides direction) {
                BeamTheme(dynamicColor = false, content = content)
            }
        }
    }

    @Composable
    private fun MeasuredText(
        text: String,
        modifier: Modifier = Modifier,
        style: TextStyle = LocalTextStyle.current,
    ) {
        Text(text, modifier = modifier, style = style, onTextLayout = { layouts[text] = it })
    }

    private fun layoutOf(text: String): TextLayoutResult {
        composeRule.waitForIdle()
        return layouts.getValue(text)
    }

    private fun assertAtRight(layout: TextLayoutResult) {
        assertEquals(layout.size.width.toFloat(), layout.getLineRight(0), TOLERANCE)
    }

    private fun TextLayoutResult.left(offset: Int): Float = getBoundingBox(offset).left

    @Composable
    private fun Components(label: @Composable (String) -> Unit) {
        Column {
            Button(onClick = {}) { label("Save") }
            // Too narrow for one line, so its lines are aligned with each other.
            Button(onClick = {}, modifier = Modifier.width(120.dp)) { label("Several words that wrap") }
            FilterChip(selected = true, onClick = {}, label = { label("Films") })
            ListItem(headlineContent = { label("Headline") }, supportingContent = { label("Supporting") })
            NavigationBar {
                NavigationBarItem(selected = true, onClick = {}, icon = {}, label = { label("Home") })
                NavigationBarItem(selected = false, onClick = {}, icon = {}, label = { label("Downloads") })
            }
        }
        AlertDialog(
            onDismissRequest = {},
            title = { label("Remove it") },
            text = { label("Gone for good") },
            confirmButton = { TextButton(onClick = {}) { label("Remove") } },
        )
    }

    @Composable
    private fun styles(): Map<String, TextStyle> =
        with(MaterialTheme.typography) {
            mapOf(
                "displayLarge" to displayLarge,
                "displayMedium" to displayMedium,
                "displaySmall" to displaySmall,
                "headlineLarge" to headlineLarge,
                "headlineMedium" to headlineMedium,
                "headlineSmall" to headlineSmall,
                "titleLarge" to titleLarge,
                "titleMedium" to titleMedium,
                "titleSmall" to titleSmall,
                "bodyLarge" to bodyLarge,
                "bodyMedium" to bodyMedium,
                "bodySmall" to bodySmall,
                "labelLarge" to labelLarge,
                "labelMedium" to labelMedium,
                "labelSmall" to labelSmall,
                "badge" to BeamTextStyles.Badge,
                "emptyStateBody" to BeamTextStyles.EmptyStateBody,
                "code" to BeamTextStyles.Code,
            )
        }

    private companion object {
        const val SENTENCE = "Playback may stutter."
        const val ARABIC = "\u0641\u064A\u0644\u0645"
        const val COMPONENT_LABELS = 10
        const val TOLERANCE = 0.5f
    }
}
