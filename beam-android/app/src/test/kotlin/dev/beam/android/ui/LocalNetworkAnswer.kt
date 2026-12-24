package dev.beam.android.ui

import dev.beam.android.core.ui.ACCESS_LOCAL_NETWORK
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/**
 * A viewer who has already allowed the local network, as one who signed in
 * on this version has.
 *
 * The fakes open the app signed in. Without this, Android 17 would hold the
 * app behind the permission's prompt, another app's window that a Robolectric
 * test cannot tap; [BeamAppLocalNetworkTest] covers that launch.
 */
internal fun allowLocalNetwork() {
    shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(ACCESS_LOCAL_NETWORK)
}
