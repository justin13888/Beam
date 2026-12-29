package dev.beam.android.core.ffi.network

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import javax.inject.Inject

/** A network the device reaches servers over. */
public data class DeviceNetwork(
    /** Tells this network from another for as long as it is up. Says nothing of its name or place. */
    val id: String,
    /** Whether the viewer pays for it by the byte. */
    val isMetered: Boolean,
)

/** Which network the device has to reach a server over. */
public interface NetworkAvailability {
    /**
     * The default network, or null while there is none: the current answer
     * first, then every change to it.
     */
    public val network: Flow<DeviceNetwork?>
}

/** Whether the device has any network at all. */
public val NetworkAvailability.isAvailable: Flow<Boolean>
    get() = network.map { it != null }.distinctUntilChanged()

/** [NetworkAvailability] from the platform's default-network callback. */
internal class ConnectivityNetworkAvailability
    @Inject
    constructor(
        @param:ApplicationContext private val context: Context,
    ) : NetworkAvailability {
        override val network: Flow<DeviceNetwork?> =
            callbackFlow {
                val manager = context.getSystemService(ConnectivityManager::class.java)
                val callback =
                    object : ConnectivityManager.NetworkCallback() {
                        // Follows every `onAvailable`, and says what that does not.
                        override fun onCapabilitiesChanged(
                            network: Network,
                            networkCapabilities: NetworkCapabilities,
                        ) {
                            trySend(network.described(networkCapabilities))
                        }

                        // Losing one network while switching to another is not
                        // being offline, so the answer is read again rather
                        // than assumed.
                        override fun onLost(network: Network) {
                            trySend(manager.current())
                        }
                    }
                // Sent before registering, because the callback says nothing
                // at all while there is no network: without it, a start with
                // none would never have a first answer to change from.
                trySend(manager.current())
                manager.registerDefaultNetworkCallback(callback)
                awaitClose { manager.unregisterNetworkCallback(callback) }
            }.conflate().distinctUntilChanged()

        private fun ConnectivityManager.current(): DeviceNetwork? =
            activeNetwork?.let { it.described(getNetworkCapabilities(it)) }

        private fun Network.described(capabilities: NetworkCapabilities?): DeviceNetwork {
            val isFree =
                capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true ||
                    (
                        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R &&
                            capabilities?.hasCapability(
                                NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED,
                            ) == true
                    )
            // One that does not say is taken for metered: the bytes may be somebody's to pay for.
            return DeviceNetwork(id = networkHandle.toString(), isMetered = !isFree)
        }
    }

@Module
@InstallIn(SingletonComponent::class)
internal interface NetworkModule {
    @Binds
    fun networkAvailability(impl: ConnectivityNetworkAvailability): NetworkAvailability
}
