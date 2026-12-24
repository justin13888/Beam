package dev.beam.android.widget

import android.app.Activity
import android.app.Application
import android.os.Looper
import android.widget.FrameLayout
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.glance.GlanceTheme
import androidx.glance.appwidget.ExperimentalGlanceRemoteViewsApi
import androidx.glance.appwidget.GlanceRemoteViews
import androidx.glance.appwidget.testing.unit.runGlanceAppWidgetUnitTest
import androidx.glance.testing.unit.hasClickAction
import androidx.glance.testing.unit.hasText
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckPreset
import com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResult.AccessibilityCheckResultType
import com.google.android.apps.common.testing.accessibility.framework.uielement.AccessibilityHierarchyAndroid
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ContinueWatchingEntry
import java.util.Locale

/**
 * The home-screen widget's content, rendered by Glance's unit-test host.
 *
 * Robolectric for the context Glance renders against; a plain [Application]
 * keeps the app's own, which loads the native core, out of the test.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class ContinueWatchingWidgetTest {
    @Test
    fun `the widget lists continue watching rows`() =
        runGlanceAppWidgetUnitTest {
            val rows =
                listOf(
                    Fixtures.continueWatching(mediaId = "movie-1", media = Fixtures.movie(title = "Le Samourai")),
                    // An episode carries its show as the media; the show's
                    // title is what the row names.
                    Fixtures.continueWatching(
                        mediaId = "show-1",
                        media = Fixtures.show(title = "Le Bureau"),
                        episode = Fixtures.episode(title = "Pilot"),
                    ),
                    // Neither half known: the row still says something.
                    Fixtures.continueWatching(mediaId = "gone", media = null),
                )

            setContext(RuntimeEnvironment.getApplication())
            provideComposable { ContinueWatchingWidget().WidgetContent(rows) }

            // Every text node, in the order the widget lays them out: the
            // heading, then one title per row in the order the core ranked.
            val texts = onAllNodes(hasText(""))
            texts.assertCountEquals(4)
            listOf("Continue watching", "Le Samourai", "Le Bureau", "Unknown title").forEachIndexed { index, text ->
                texts[index].assert(hasText(text))
            }
            // The list as a whole opens the app.
            onAllNodes(hasClickAction()).assertCountEquals(1)
        }

    @Test
    fun `an update in a fresh process reads the stored servers before it asks one`() =
        runTest {
            val playback = FakePlaybackRepository()
            var askedBeforeRestore: Boolean? = null
            val servers =
                FakeServerRepository(listOf(Fixtures.server(isActive = true))).apply {
                    beforeRestore = { askedBeforeRestore = playback.continueWatchingLimits.isNotEmpty() }
                }

            val entries = ContinueWatchingWidget().entries(servers, playback)

            assertEquals(false, askedBeforeRestore)
            assertEquals(playback.continueWatchingRows, entries)
        }

    @Test
    fun `a server that cannot be asked leaves the widget its empty text`() =
        runTest {
            val playback = FakePlaybackRepository().apply { failWith = BeamException.Network("offline", true) }

            assertEquals(
                emptyList<ContinueWatchingEntry>(),
                ContinueWatchingWidget().entries(FakeServerRepository(), playback),
            )
        }

    /**
     * The views the launcher is handed, inflated as it inflates them, at the
     * size of a widget three cells by two. A launcher may give it less, and
     * cuts off what does not fit, which no check here can know.
     */
    @Test
    fun `the widget passes the accessibility checks at every font scale`() =
        runTest {
            val rows =
                List(3) { Fixtures.continueWatching(mediaId = "movie-$it", media = Fixtures.movie(title = "Film $it")) }
            listOf(1f, LargestFontScale).forEach { fontScale ->
                RuntimeEnvironment.setFontScale(fontScale)
                listOf(rows, emptyList()).forEach { entries ->
                    assertEquals("at font scale $fontScale", emptyList<String>(), accessibilityFindings(entries))
                }
            }
        }

    @OptIn(ExperimentalGlanceRemoteViewsApi::class)
    private suspend fun accessibilityFindings(entries: List<ContinueWatchingEntry>): List<String> {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val views =
            GlanceRemoteViews()
                .compose(activity, DpSize(280.dp, 200.dp)) {
                    GlanceTheme { ContinueWatchingWidget().WidgetContent(entries) }
                }.remoteViews
        val launcher = FrameLayout(activity)
        activity.setContentView(launcher)
        val density = activity.resources.displayMetrics.density
        launcher.addView(
            views.apply(activity, launcher),
            FrameLayout.LayoutParams((280 * density).toInt(), (200 * density).toInt()),
        )
        shadowOf(Looper.getMainLooper()).idle()

        val hierarchy = AccessibilityHierarchyAndroid.newBuilder(launcher).build()
        return AccessibilityCheckPreset
            .getAccessibilityHierarchyChecksForPreset(AccessibilityCheckPreset.LATEST)
            .flatMap { it.runCheckOnHierarchy(hierarchy) }
            .filter { it.type == AccessibilityCheckResultType.ERROR || it.type == AccessibilityCheckResultType.WARNING }
            .map { it.getMessage(Locale.ENGLISH).toString() }
    }

    @Test
    fun `an empty list says so rather than leaving the widget blank`() =
        runGlanceAppWidgetUnitTest {
            setContext(RuntimeEnvironment.getApplication())
            provideComposable { ContinueWatchingWidget().WidgetContent(emptyList()) }

            onNode(hasText("Nothing in progress")).assertExists()
            onAllNodes(hasClickAction()).assertCountEquals(0)
        }
}
