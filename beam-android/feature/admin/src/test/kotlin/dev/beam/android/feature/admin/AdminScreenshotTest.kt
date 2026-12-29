package dev.beam.android.feature.admin

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.AdminFixtures
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.offlineFailure
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.LogLevel
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.ScanJobState
import uniffi.beam_client_core.UploadLimits

/** Every page of the admin area, in every state it has, across the screenshot matrix (#532). */
@RunWith(ParameterizedRobolectricTestRunner::class)
class AdminScreenshotTest(
    private val page: AdminPageFixture,
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("admin-${page.slug}", case) { state -> page.Content(state) }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}-{1}")
        fun cases(): List<Array<Any>> =
            AdminPageFixture.entries.flatMap { page ->
                ScreenshotMatrix.cases(page.states).map { arrayOf(page, it) }
            }
    }
}

/**
 * Each admin page, drawn in a [ScreenState] from the shared fixtures.
 *
 * A page whose state is a `LoadState` -- the dashboard, the library telemetry
 * preview, a title's metadata -- has no empty state: what it loads is one
 * record, there or failed. The paged lists and the event feed have all four.
 */
enum class AdminPageFixture(
    val slug: String,
    val states: Set<ScreenState>,
) {
    Dashboard("dashboard", setOf(ScreenState.Loading, ScreenState.Error, ScreenState.Content)) {
        @Composable
        override fun Content(state: ScreenState) {
            AdminScreen(
                state =
                    loadStateIn(state) {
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
                        )
                    },
                onScan = {},
                onDeleteLibrary = {},
                onSetUserDisabled = { _, _ -> },
                onRetry = {},
            )
        }
    },
    Logs("logs", ScreenState.entries.toSet()) {
        @Composable
        override fun Content(state: ScreenState) {
            LogsScreen(
                state =
                    pagedIn(
                        state,
                        listOf(
                            AdminFixtures.logEntry(),
                            AdminFixtures.logEntry(
                                id = "log-2",
                                message = "Could not read /media/films/broken.mkv",
                                level = LogLevel.ERROR,
                            ),
                        ),
                    ),
                onBack = {},
                onRefresh = {},
                onLoadMore = {},
            )
        }
    },
    Events("events", ScreenState.entries.toSet()) {
        @Composable
        override fun Content(state: ScreenState) {
            EventsScreen(
                state =
                    when (state) {
                        ScreenState.Loading -> {
                            AdminEventsUiState(isLoading = true)
                        }

                        ScreenState.Empty -> {
                            AdminEventsUiState()
                        }

                        ScreenState.Error -> {
                            AdminEventsUiState(error = offlineFailure().message)
                        }

                        ScreenState.Content -> {
                            AdminEventsUiState(
                                events =
                                    listOf(
                                        AdminFixtures.event(),
                                        AdminFixtures.event(id = "event-2", message = "Scan started"),
                                    ),
                            )
                        }
                    },
                onBack = {},
                onRefresh = {},
            )
        }
    },
    UploadLimits("upload-limits", setOf(ScreenState.Loading, ScreenState.Error, ScreenState.Content)) {
        @Composable
        override fun Content(state: ScreenState) {
            UploadLimitsScreen(
                state =
                    when (state) {
                        ScreenState.Loading -> {
                            UploadLimitsUiState()
                        }

                        ScreenState.Error -> {
                            UploadLimitsUiState(isBusy = false, error = offlineFailure().message, isRetryable = true)
                        }

                        ScreenState.Content -> {
                            UploadLimitsUiState(
                                inForce = UploadLimits(serverKbps = 7_500u, perUserKbps = null),
                                typed = mapOf(UploadLimit.PER_USER to "0.1"),
                                refused = setOf(UploadLimit.PER_USER),
                                isBusy = false,
                            )
                        }

                        ScreenState.Empty -> {
                            error("the upload limits have no $state state")
                        }
                    },
                onBack = {},
                onRefresh = {},
                onType = { _, _ -> },
                onSave = {},
                onRemove = {},
                onUseConfigured = {},
            )
        }
    },
    LibraryTelemetry("library-telemetry", setOf(ScreenState.Loading, ScreenState.Error, ScreenState.Content)) {
        @Composable
        override fun Content(state: ScreenState) {
            LibraryTelemetryScreen(
                state = loadStateIn(state) { AdminFixtures.libraryTelemetryPreview() },
                onBack = {},
                onRefresh = {},
            )
        }
    },
    Metadata("metadata", ScreenState.entries.toSet()) {
        @Composable
        override fun Content(state: ScreenState) {
            MetadataListScreen(
                state =
                    pagedIn(
                        state,
                        listOf(
                            AdminFixtures.enrichment(),
                            AdminFixtures.enrichment(
                                mediaId = "title-2",
                                title = "Heat",
                                status = EnrichmentStatus.ENRICHED,
                                lastError = null,
                            ),
                        ),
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
    Title("title", setOf(ScreenState.Loading, ScreenState.Error, ScreenState.Content)) {
        @Composable
        override fun Content(state: ScreenState) {
            TitleMetadataScreen(
                title = "Dark",
                state =
                    when (state) {
                        ScreenState.Loading -> {
                            TitleMetadataUiState()
                        }

                        ScreenState.Error -> {
                            TitleMetadataUiState(error = offlineFailure().message)
                        }

                        ScreenState.Content -> {
                            TitleMetadataUiState(
                                enrichment = AdminFixtures.enrichment(lockedFields = listOf(MetadataField.TITLE)),
                                candidates =
                                    listOf(
                                        AdminFixtures.candidate(),
                                        AdminFixtures.candidate(
                                            externalRef = "tmdb:1",
                                            title = "Dark Matter",
                                            score = 0.4,
                                        ),
                                    ),
                                locks = setOf(MetadataField.TITLE, MetadataField.DESCRIPTION),
                            )
                        }

                        ScreenState.Empty -> {
                            error("a title's metadata has no $state state")
                        }
                    },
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
    abstract fun Content(state: ScreenState)

    override fun toString(): String = slug
}

/** A page that loads one record, in [state]; [content] is the record. */
private fun <T> loadStateIn(
    state: ScreenState,
    content: () -> T,
): LoadState<T> =
    when (state) {
        ScreenState.Loading -> {
            LoadState.Loading()
        }

        ScreenState.Error -> {
            val failure = offlineFailure()
            LoadState.Failure(failure.message, failure.retryable)
        }

        ScreenState.Content -> {
            LoadState.Success(content())
        }

        ScreenState.Empty -> {
            error("a page that loads one record has no $state state")
        }
    }

/** A paged list in [state]; [items] are its rows when it has any. */
private fun <T> pagedIn(
    state: ScreenState,
    items: List<T>,
): PagedUiState<T> =
    when (state) {
        ScreenState.Loading -> PagedUiState(isLoading = true)
        ScreenState.Empty -> PagedUiState()
        ScreenState.Error -> PagedUiState(error = offlineFailure().message)
        ScreenState.Content -> PagedUiState(items = items, total = items.size.toULong())
    }
