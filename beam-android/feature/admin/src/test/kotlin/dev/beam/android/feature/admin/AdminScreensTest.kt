package dev.beam.android.feature.admin

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.AdminFixtures
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.LogLevel
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.ScanJobState

/**
 * Every page of the admin area, populated, put through the screen checks at
 * the default and the largest font scale.
 *
 * Rendered on a tall screen so the dashboard's whole list is composed and
 * checked, not just the part a phone shows before scrolling.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h2400dp-xhdpi")
class AdminScreensTest(
    private val page: Page,
) {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `the page passes the accessibility checks`() {
        composeRule.setScreen { page.Content() }

        composeRule.assertAccessible()
    }

    @Test
    fun `the page at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { page.Content() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/admin-${page.slug}-font-scale-2.png")
    }

    enum class Page(
        val slug: String,
    ) {
        Dashboard("dashboard") {
            @Composable
            override fun Content() {
                AdminScreen(
                    state =
                        LoadState.Success(
                            AdminUiState(
                                status = Fixtures.adminStatus(),
                                libraries =
                                    listOf(
                                        Fixtures.library(),
                                        Fixtures.library(id = "library-2", name = "Series"),
                                    ),
                                users =
                                    listOf(
                                        Fixtures.adminUser(isAdmin = true),
                                        Fixtures.adminUser(
                                            id = "user-2",
                                            displayName = "Grace Hopper",
                                            disabled = true,
                                        ),
                                    ),
                                scans =
                                    mapOf(
                                        "library-2" to
                                            Fixtures.scanJob(libraryId = "library-2", state = ScanJobState.RUNNING),
                                    ),
                                telemetry = Fixtures.playbackTelemetry(),
                            ),
                        ),
                    onScan = {},
                    onDeleteLibrary = {},
                    onSetUserDisabled = { _, _ -> },
                    onRetry = {},
                )
            }
        },
        Logs("logs") {
            @Composable
            override fun Content() {
                LogsScreen(
                    state =
                        PagedUiState(
                            items =
                                listOf(
                                    AdminFixtures.logEntry(),
                                    AdminFixtures.logEntry(
                                        id = "log-2",
                                        message = "Could not read /media/films/broken.mkv",
                                        level = LogLevel.ERROR,
                                    ),
                                ),
                            total = 2uL,
                        ),
                    onBack = {},
                    onRefresh = {},
                    onLoadMore = {},
                )
            }
        },
        Events("events") {
            @Composable
            override fun Content() {
                EventsScreen(
                    state =
                        AdminEventsUiState(
                            events =
                                listOf(
                                    AdminFixtures.event(),
                                    AdminFixtures.event(id = "event-2", message = "Scan started"),
                                ),
                        ),
                    onBack = {},
                    onRefresh = {},
                )
            }
        },
        LibraryTelemetry("library-telemetry") {
            @Composable
            override fun Content() {
                LibraryTelemetryScreen(
                    state = LoadState.Success(AdminFixtures.libraryTelemetryPreview()),
                    onBack = {},
                    onRefresh = {},
                )
            }
        },
        Metadata("metadata") {
            @Composable
            override fun Content() {
                MetadataListScreen(
                    state =
                        PagedUiState(
                            items =
                                listOf(
                                    AdminFixtures.enrichment(),
                                    AdminFixtures.enrichment(
                                        mediaId = "title-2",
                                        title = "Heat",
                                        status = EnrichmentStatus.ENRICHED,
                                        lastError = null,
                                    ),
                                ),
                            total = 2uL,
                        ),
                    status = EnrichmentStatus.UNMATCHED,
                    onStatus = {},
                    onBack = {},
                    onRefresh = {},
                    onLoadMore = {},
                    onOpenTitle = { _, _ -> },
                )
            }
        },
        Title("title") {
            @Composable
            override fun Content() {
                TitleMetadataScreen(
                    title = "Dark",
                    state =
                        TitleMetadataUiState(
                            enrichment = AdminFixtures.enrichment(lockedFields = listOf(MetadataField.TITLE)),
                            candidates =
                                listOf(
                                    AdminFixtures.candidate(),
                                    AdminFixtures.candidate(externalRef = "tmdb:1", title = "Dark Matter", score = 0.4),
                                ),
                            locks = setOf(MetadataField.TITLE, MetadataField.DESCRIPTION),
                        ),
                    onBack = {},
                    onSearch = { _, _ -> },
                    onFixMatch = {},
                    onClearMatch = {},
                    onToggleLock = {},
                    onSaveLocks = {},
                )
            }
        },
        ;

        @Composable
        abstract fun Content()

        override fun toString(): String = slug
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun pages(): List<Array<Any>> = Page.entries.map { arrayOf(it) }
    }
}
