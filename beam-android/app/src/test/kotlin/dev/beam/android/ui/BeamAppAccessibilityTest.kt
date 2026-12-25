package dev.beam.android.ui

import android.content.Context
import androidx.annotation.StringRes
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.R
import dev.beam.android.core.ffi.demo.DemoMode
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.prepareDevice
import dev.beam.android.navigation.TopLevel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.ParameterizedRobolectricTestRunner.Parameters
import org.robolectric.annotation.Config
import javax.inject.Inject

/**
 * The checks every feature screen passes on its own (#531), run over the app
 * around them: the navigation bar or rail, each destination inside it, a list
 * and its detail sharing a window, and the app's own dialog.
 *
 * The real activity, so a bar that leaves a screen too little room, or an
 * inset nobody consumed, is seen here and nowhere else.
 */
@HiltAndroidTest
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "w400dp-h800dp-xhdpi")
class BeamAppAccessibilityTest(
    private val fontScale: Float,
) {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var servers: FakeServerRepository

    @Inject
    lateinit var preferences: FakePreferencesRepository

    @Inject
    lateinit var demo: DemoMode

    @Before
    fun setUp() {
        hilt.inject()
        allowLocalNetwork()
        prepareDevice(fontScale)
        // Beam's own palette: a wallpaper's depends on the host.
        runBlocking { preferences.update { it.copy(paletteSource = PaletteSource.Brand) } }
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `every destination passes the checks inside the navigation bar`() = checkEveryDestination()

    @Test
    @Config(qualifiers = TABLET)
    fun `every destination passes the checks beside the navigation rail`() = checkEveryDestination()

    @Test
    @Config(qualifiers = TABLET)
    fun `a list and its detail pass the checks in one window`() =
        launch {
            open(TopLevel.Libraries)
            compose.onNodeWithText("Films").performClick()
            compose.assertAccessible()

            open(TopLevel.Settings)
            compose.onNodeWithText("Watch history").performScrollTo().performClick()
            compose.assertAccessible()
        }

    @Test
    fun `sign-in passes the checks in the light theme and the dark`() {
        runBlocking { servers.restore().forEach { servers.removeServer(it.id) } }
        listOf(ThemeMode.Light, ThemeMode.Dark).forEach { theme ->
            runBlocking { preferences.update { it.copy(themeMode = theme) } }
            launch { compose.assertAccessible() }
        }
    }

    @Test
    fun `the demo, marked as one, passes the checks in the light theme and the dark`() {
        demo.enter()
        listOf(ThemeMode.Light, ThemeMode.Dark).forEach { theme ->
            runBlocking { preferences.update { it.copy(themeMode = theme) } }
            launch {
                compose.onNodeWithText(string(R.string.demo_bar_label)).assertExists()
                compose.assertAccessible()
            }
        }
    }

    @Test
    fun `the storage reset notice passes the checks and goes once it is read`() {
        preferences.storageWasReset.value = true
        launch {
            compose.onNodeWithText(string(R.string.storage_reset_title)).assertExists()
            compose.assertAccessible()

            compose.onNodeWithText(string(R.string.storage_reset_dismiss)).performClick()

            compose.onNodeWithText(string(R.string.storage_reset_title)).assertDoesNotExist()
        }
    }

    private fun checkEveryDestination() =
        launch {
            TopLevel.entries.forEach { destination ->
                open(destination)
                compose.assertAccessible()
            }
        }

    private fun open(destination: TopLevel) {
        compose.onNode(hasText(string(destination.label())) and hasClickAction()).performClick()
        compose.waitForIdle()
    }

    private fun launch(check: () -> Unit) {
        ActivityScenario.launch(MainActivity::class.java).use {
            compose.waitForIdle()
            check()
        }
    }

    private fun string(
        @StringRes id: Int,
    ): String = ApplicationProvider.getApplicationContext<Context>().getString(id)

    companion object {
        private const val TABLET = "w1280dp-h800dp-land-xhdpi"

        @JvmStatic
        @Parameters(name = "font scale {0}")
        fun fontScales(): List<Array<Any>> = listOf(arrayOf(1f), arrayOf(LargestFontScale))
    }
}
