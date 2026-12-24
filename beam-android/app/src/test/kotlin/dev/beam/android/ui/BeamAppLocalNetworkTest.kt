package dev.beam.android.ui

import android.content.pm.PackageManager
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ActivityScenario
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import dagger.hilt.android.testing.HiltAndroidRule
import dagger.hilt.android.testing.HiltAndroidTest
import dagger.hilt.android.testing.HiltTestApplication
import dev.beam.android.MainActivity
import dev.beam.android.core.testing.refuseArtwork
import dev.beam.android.core.ui.ACCESS_LOCAL_NETWORK
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * Opening the app signed in, on a device that has not granted the local
 * network permission, asks for it and then shows the app (#552).
 *
 * The real activity at the API level Robolectric runs, so the request goes out
 * through the activity and its answer comes back the way the system delivers
 * one. The gate's own rules are in `:core:ui`'s `LocalNetworkPermissionTest`.
 */
@HiltAndroidTest
@RunWith(RobolectricTestRunner::class)
@Config(application = HiltTestApplication::class)
class BeamAppLocalNetworkTest {
    @get:Rule(order = 0)
    val hilt = HiltAndroidRule(this)

    @get:Rule(order = 1)
    val compose = createEmptyComposeRule()

    @Before
    fun setUp() {
        hilt.inject()
        refuseArtwork()
    }

    @OptIn(DelicateCoilApi::class)
    @After
    fun tearDown() = SingletonImageLoader.reset()

    @Test
    fun `allowing the local network at launch shows the app`() =
        assertAppShowsOnceAnswered(PackageManager.PERMISSION_GRANTED)

    @Test
    fun `refusing the local network at launch still shows the app`() =
        assertAppShowsOnceAnswered(PackageManager.PERMISSION_DENIED)

    private fun assertAppShowsOnceAnswered(answer: Int) {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            compose.waitForIdle()
            compose.onNodeWithText("Settings").assertDoesNotExist()

            scenario.onActivity { activity ->
                val request = shadowOf(activity).lastRequestedPermission
                assertEquals(listOf(ACCESS_LOCAL_NETWORK), request.requestedPermissions.toList())
                activity.onRequestPermissionsResult(
                    request.requestCode,
                    request.requestedPermissions,
                    intArrayOf(answer),
                )
            }

            compose.waitForIdle()
            compose.onNodeWithText("Settings").assertExists()
        }
    }
}
