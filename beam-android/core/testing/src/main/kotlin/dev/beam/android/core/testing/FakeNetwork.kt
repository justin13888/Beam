package dev.beam.android.core.testing

import dev.beam.android.core.ffi.network.DeviceNetwork
import dev.beam.android.core.ffi.network.NetworkAvailability
import kotlinx.coroutines.flow.MutableStateFlow

/** A network a test takes away and gives back. */
public class FakeNetwork(
    initial: DeviceNetwork? = WIFI,
) : NetworkAvailability {
    override val network: MutableStateFlow<DeviceNetwork?> = MutableStateFlow(initial)

    public companion object {
        /** One nobody pays for by the byte. */
        public val WIFI: DeviceNetwork = DeviceNetwork(id = "wifi", isMetered = false)

        /** One somebody does. */
        public val CELLULAR: DeviceNetwork = DeviceNetwork(id = "cellular", isMetered = true)
    }
}
