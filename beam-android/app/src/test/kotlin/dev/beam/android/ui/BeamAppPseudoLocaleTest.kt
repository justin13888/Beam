package dev.beam.android.ui

import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import coil3.serviceLoaderEnabled
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.R
import dev.beam.android.core.testing.FakePlaybackRepository
import org.junit.After
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import javax.inject.Inject

/**
 * The app under the `ar-XB` pseudo-locale: every string mirrored and marked
 * right-to-left, which the debug build generates from the English resources
 * (`isPseudoLocalesEnabled`, #529).
 *
 * The real activity and navigation, with the core replaced by the fakes in
 * `dev.beam.android.di`, as in [BeamAppBackStackTest]. What it pins is what a
 * right-to-left reader sees: the strings come from resources rather than from
 * Kotlin (a hard-coded label would stay English here), and the layout is
 * mirrored, so the first destination sits at the right-hand end of the bar.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class, qualifiers = "ar-rXB")
class BeamAppPseudoLocaleTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Inject
    lateinit var playback: FakePlaybackRepository

    @OptIn(DelicateCoilApi::class)
    @Before
    fun setUp() {
        hilt.inject()
        // As in BeamAppBackStackTest: no poster may reach for the network.
        SingletonImageLoader.setUnsafe(
            ImageLoader.Builder(ApplicationProvider.getApplicationContext()).serviceLoaderEnabled(false).build(),
        )
        playback.continueWatchingRows = emptyList()
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `under ar-XB the navigation is pseudo-localized and laid out right to left`() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            var home = ""
            var settings = ""
            scenario.onActivity { activity ->
                home = activity.getString(R.string.nav_home)
                settings = activity.getString(R.string.nav_settings)
            }
            // The pseudo-locale's own text, not the English fallback: were it
            // "Home", the debug build had generated no ar-XB resources and the
            // rest of this test would prove nothing about them.
            assertNotEquals("Home", home)

            val homeBounds = compose.onNodeWithText(home).getUnclippedBoundsInRoot()
            val settingsBounds = compose.onNodeWithText(settings).getUnclippedBoundsInRoot()
            assertTrue(
                "Home is the first destination, so right to left it is at the right " +
                    "of Settings (Home $homeBounds, Settings $settingsBounds)",
                homeBounds.left > settingsBounds.left,
            )
        }
    }
}
