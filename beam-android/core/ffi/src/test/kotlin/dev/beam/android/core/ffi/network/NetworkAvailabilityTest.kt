package dev.beam.android.core.ffi.network

import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowNetwork
import org.robolectric.shadows.ShadowNetworkCapabilities

/** What the platform says of the default network, as the app reads it. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class NetworkAvailabilityTest {
    private val context = RuntimeEnvironment.getApplication()
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private val seen = mutableListOf<DeviceNetwork?>()

    @Test
    fun `a network is metered unless it says it is not`() =
        following {
            val network = ShadowNetwork.newInstance(7)
            callback().onCapabilitiesChanged(network, capabilities())
            assertTrue(seen.last()!!.isMetered)

            for (free in listOf(
                NetworkCapabilities.NET_CAPABILITY_NOT_METERED,
                NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED,
            )) {
                callback().onCapabilitiesChanged(network, capabilities(free))
                assertFalse(seen.last()!!.isMetered)
            }
        }

    @Test
    fun `another network has another name`() =
        following {
            callback().onCapabilitiesChanged(ShadowNetwork.newInstance(7), capabilities())
            val first = seen.last()!!.id
            callback().onCapabilitiesChanged(ShadowNetwork.newInstance(8), capabilities())

            assertNotEquals(first, seen.last()!!.id)
        }

    @Test
    fun `losing the last network is being offline, and losing another is not`() =
        following {
            val lost = ShadowNetwork.newInstance(7)
            callback().onCapabilitiesChanged(lost, capabilities())
            callback().onLost(lost)
            assertNotNull("the default network is still up", seen.last())

            shadowOf(manager).setActiveNetworkInfo(null)
            callback().onLost(lost)
            assertNull(seen.last())
        }

    private fun following(body: () -> Unit) =
        runTest(UnconfinedTestDispatcher()) {
            follow()
            assertEquals("the current answer comes first", 1, seen.size)
            body()
        }

    private fun TestScope.follow() {
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
            ConnectivityNetworkAvailability(context).network.collect { seen += it }
        }
    }

    private fun callback() = shadowOf(manager).networkCallbacks.single()

    private fun capabilities(vararg with: Int): NetworkCapabilities =
        ShadowNetworkCapabilities.newInstance().also { made ->
            shadowOf(made).removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
            with.forEach { shadowOf(made).addCapability(it) }
        }
}
