package dev.beam.android.e2e.store

import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.espresso.Espresso
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.beam.android.MainActivity
import dev.beam.android.e2e.AppDriver
import dev.beam.android.e2e.E2eStack
import dev.beam.android.e2e.FailureScreen
import dev.beam.android.e2e.Screens
import dev.beam.android.e2e.e2eStackClient
import dev.beam.android.e2e.isPermissionPromptShown
import dev.beam.android.testing.dex.ADMIN
import dev.beam.android.testing.dex.DexBrowser
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import dev.beam.android.R as AppR
import dev.beam.android.feature.auth.R as AuthR
import dev.beam.android.feature.explore.R as ExploreR
import dev.beam.android.feature.settings.R as SettingsR

/**
 * Takes the images Play's store listing needs, from the real app over the
 * real stack: `mise run android:play:assets` (`scripts/play-assets.sh`).
 *
 * Not a journey, and it asserts nothing about the app: it lives here because
 * it drives the app exactly as the journeys do. The library is the Blender
 * open movies `beam-android/e2e/store` describes, and only `--store` serves
 * it, so `android:e2e` leaves this package out.
 *
 * One device stands in for every form factor by changing its window size and
 * density ([FormFactor]), so the app is installed and signed in to once and
 * lays itself out for each as it would when a foldable opens.
 */
@RunWith(AndroidJUnit4::class)
class PlayAssetsTest {
    @get:Rule(order = 0)
    val compose = createAndroidComposeRule<MainActivity>()

    @get:Rule(order = 1)
    val failureScreen = FailureScreen()

    private val app by lazy { AppDriver(compose, Screens("sign-in")) }
    private val artwork = ArtworkLoads()

    @Before
    fun prepare() {
        artwork.install()
        StoreDevice.enterDemoMode()
    }

    @After
    fun restore() {
        StoreDevice.reset()
    }

    @Test
    fun captureEverything() {
        drawIcon()
        drawFeatureGraphic()

        app.waitFor(hasText(app.string(AuthR.string.auth_connect_title)), AppDriver.NETWORK_TIMEOUT_MS)
        app.signIn(E2eStack.serverA, ADMIN, DexBrowser(e2eStackClient()))
        app.waitFor(app.card(FEATURED), AppDriver.NETWORK_TIMEOUT_MS)
        check(!isPermissionPromptShown()) { "a permission prompt is over the app" }
        useBrandDarkTheme()
        StoreDevice.presentDecodersAsHardware(compose.activity)
        DOWNLOADED.forEach(::download)

        // The player last, in every form factor: playing moves what Home
        // offers to continue, and each set should show the same shelf.
        FormFactor.entries.forEach(::captureBrowsing)
        FormFactor.entries.forEach(::capturePlayer)
    }

    // --- The screens ---------------------------------------------------------

    private fun captureBrowsing(form: FormFactor) {
        form.apply()
        for (shot in form.shots - Shot.Player) {
            form.sizeFor(shot)?.let(StoreDevice::resize)
            when (shot) {
                Shot.Home -> {
                    openTab(AppR.string.nav_home)
                    app.waitFor(app.card(FEATURED), AppDriver.NETWORK_TIMEOUT_MS)
                }

                Shot.Libraries -> {
                    openTab(AppR.string.nav_libraries)
                    app.waitFor(hasText(E2eStack.LIBRARY) and hasClickAction(), AppDriver.NETWORK_TIMEOUT_MS)
                }

                Shot.Explore -> {
                    openTab(AppR.string.nav_explore)
                    app.waitFor(hasSetTextAction() or hasText(app.string(ExploreR.string.explore_search_placeholder)))
                    app.waitFor(app.card(FIRST_BY_TITLE), AppDriver.NETWORK_TIMEOUT_MS)
                }

                Shot.Detail -> {
                    openFeatured()
                }

                Shot.Downloads -> {
                    openTab(AppR.string.nav_downloads)
                    app.waitFor(app.downloadedSection())
                }

                Shot.History -> {
                    val row = hasText(app.string(SettingsR.string.settings_watch_history)) and hasClickAction()
                    app.openSettingsAt(row)
                    app.click(row)
                    app.waitFor(hasText(WATCHED, substring = true), AppDriver.NETWORK_TIMEOUT_MS)
                }

                Shot.Settings -> {
                    openTab(AppR.string.nav_settings)
                    app.waitFor(hasText(app.string(SettingsR.string.settings_servers)))
                }

                Shot.Player -> {
                    error("the player is captured on its own")
                }
            }
            capture(form, shot)
            if (shot == Shot.Detail || shot == Shot.History) back()
        }
    }

    private fun capturePlayer(form: FormFactor) {
        form.apply()
        // Not from Home: once played, the film's first card there is the one
        // in Continue watching, which resumes it rather than opening its page.
        openFromExplore(FEATURED)
        app.waitFor(app.playAction(), AppDriver.NETWORK_TIMEOUT_MS)
        app.click(app.playAction())
        app.awaitPlaying()
        // Turned on its side once the film is up, as a viewer would: on a
        // phone lying down, the detail page's Play is below the fold.
        form.sizeFor(Shot.Player)?.let(StoreDevice::resize)
        app.pause()
        app.seekTo(compose, PLAYER_FRACTION)
        capture(form, Shot.Player)
        app.closePlayer()
        form.apply()
        app.waitFor(app.playAction())
        back()
    }

    private fun openFeatured() {
        openTab(AppR.string.nav_home)
        app.waitFor(app.card(FEATURED), AppDriver.NETWORK_TIMEOUT_MS)
        app.click(app.card(FEATURED))
        app.waitFor(app.playAction(), AppDriver.NETWORK_TIMEOUT_MS)
    }

    private fun openFromExplore(title: String) {
        openTab(AppR.string.nav_explore)
        app.waitFor(app.card(FIRST_BY_TITLE), AppDriver.NETWORK_TIMEOUT_MS)
        compose.scrollTo(app.card(title))
        app.click(app.card(title))
    }

    /** A top-level destination, from its first row. */
    private fun openTab(label: Int) {
        app.click(app.tab(label))
        compose.waitForIdle()
        if (app.exists(verticalList)) {
            compose.onAllNodes(verticalList).onFirst().performScrollToIndex(0)
        }
    }

    private fun back() {
        Espresso.pressBack()
        compose.waitForIdle()
    }

    // --- Getting ready -------------------------------------------------------

    /**
     * Beam's own colours in the dark theme: the default takes its palette
     * from the wallpaper, which would make the listing the emulator's.
     */
    private fun useBrandDarkTheme() {
        choose(SettingsR.string.settings_theme, SettingsR.string.settings_theme_dark)
        choose(SettingsR.string.settings_colour, SettingsR.string.settings_palette_brand)
    }

    /** Tap the row [title] through its values until it reads [value]. */
    private fun choose(
        title: Int,
        value: Int,
    ) {
        val row = hasText(app.string(title)) and hasClickAction()
        val chosen = row and hasText(app.string(value))
        app.openSettingsAt(row)
        repeat(MAX_CHOICES) {
            if (app.exists(chosen)) return
            app.click(row)
            compose.waitForIdle()
        }
        app.waitFor(chosen)
    }

    private fun download(title: String) {
        openFromExplore(title)
        app.waitFor(app.downloadAction(), AppDriver.NETWORK_TIMEOUT_MS)
        app.click(app.downloadAction())
        back()
        app.click(app.tab(AppR.string.nav_downloads))
        val finished: SemanticsMatcher = hasText(title)
        app.waitFor(app.downloadedSection(), DOWNLOAD_TIMEOUT_MS)
        app.waitUntil("$title to be downloaded", DOWNLOAD_TIMEOUT_MS) {
            app.exists(finished) && !app.exists(app.downloadingSection())
        }
    }

    // --- Capturing -----------------------------------------------------------

    private fun capture(
        form: FormFactor,
        shot: Shot,
    ) {
        compose.waitForIdle()
        artwork.await(compose)
        compose.waitForIdle()
        StoreDevice.capture(form, shot)
    }

    private companion object {
        /** On Home's first shelf, and the one the detail and player shots open. */
        const val FEATURED = "Spring"

        /** Explore sorts by title, so its first poster. */
        const val FIRST_BY_TITLE = "Agent 327"

        /** In the watch history `catalog.sql` seeds. */
        const val WATCHED = "Sprite Fright"

        val DOWNLOADED = listOf("Coffee Run", "Hero", "Glass Half")

        /** How far into [FEATURED] the player is stopped. */
        const val PLAYER_FRACTION = 0.42f

        /** No choice in Settings has more values than this. */
        const val MAX_CHOICES = 4

        const val DOWNLOAD_TIMEOUT_MS = 180_000L
    }
}
