package dev.beam.android.feature.explore

import androidx.compose.runtime.Composable
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeContentTestRule
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.MediaLanguages

/**
 * Explore, rendered with a query, a filter and results, and put through the
 * screen checks. Its references are [ExploreScreenshotTest]'s.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class ExploreScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `explore passes the accessibility checks`() {
        composeRule.setScreen { Explore() }

        composeRule.assertAccessible()
    }

    @Test
    fun `explore passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Explore() }

        composeRule.assertAccessible()
    }

    @Test
    fun `a language is picked by name and sent by tag, each to its own filter`() {
        val audio = mutableListOf<String?>()
        val subtitles = mutableListOf<String?>()
        val state =
            ExploreUiState(
                languages = MediaLanguages(audio = listOf("de", "ja"), subtitle = listOf("en", "de")),
                audioLanguage = "ja",
            )
        composeRule.setScreen {
            Explore(state, onAudioLanguageChange = { audio += it }, onSubtitleLanguageChange = { subtitles += it })
        }

        composeRule.pick(chip = "Audio: Japanese", option = "German")
        composeRule.pick(chip = "Audio: Japanese", option = "Any audio")
        composeRule.pick(chip = "Any subtitles", option = "English")

        assertEquals(listOf("de", null), audio)
        assertEquals(listOf<String?>("en"), subtitles)
    }

    @Test
    fun `a language filter with nothing to choose is not offered`() {
        composeRule.setScreen { Explore(ExploreUiState()) }

        composeRule.onNodeWithText("Any audio").assertDoesNotExist()
        composeRule.onNodeWithText("Any subtitles").assertDoesNotExist()
    }

    private fun ComposeContentTestRule.pick(
        chip: String,
        option: String,
    ) {
        onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.HorizontalScrollAxisRange))
            .performScrollToNode(hasText(chip))
        onNodeWithText(chip).performClick()
        onNodeWithText(option).performClick()
    }

    @Composable
    private fun Explore(
        state: ExploreUiState = exploreIn(ScreenState.Content),
        onAudioLanguageChange: (String?) -> Unit = {},
        onSubtitleLanguageChange: (String?) -> Unit = {},
    ) {
        ExploreScreen(
            state = state,
            onQueryChange = {},
            onGenreChange = {},
            onMediaTypeChange = {},
            onAudioLanguageChange = onAudioLanguageChange,
            onSubtitleLanguageChange = onSubtitleLanguageChange,
            onSortChange = { _, _ -> },
            onClearFilters = {},
            onLoadMore = {},
            onRetry = {},
            onOpenMedia = {},
        )
    }
}
