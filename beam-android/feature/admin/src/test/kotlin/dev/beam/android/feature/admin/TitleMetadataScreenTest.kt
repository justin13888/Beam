package dev.beam.android.feature.admin

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import dev.beam.android.core.testing.AdminFixtures
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.TitleFile

/** A title's own page names every file it came from (FR-616). */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h880dp-mdpi")
class TitleMetadataScreenTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `a title with more files than its status names shows every path`() {
        val paths = (1..LISTED_FILES + 2).map { "Dark/Season 1/E$it.mkv" }
        compose.setScreen {
            TitleMetadataScreen(
                title = "Dark",
                state =
                    TitleMetadataUiState(
                        enrichment = AdminFixtures.enrichment(files = paths.map { TitleFile("TV", it) }),
                    ),
                onBack = {},
                onSearch = { _, _ -> },
                onFixMatch = {},
                onClearMatch = {},
                onToggleLock = {},
                onSaveLocks = {},
            )
        }

        for (path in paths) {
            compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(path))
            compose.onNodeWithText(path).assertIsDisplayed()
        }
    }
}
