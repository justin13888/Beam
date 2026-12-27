package dev.beam.android.television

import android.app.Application
import android.content.pm.PackageManager
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import org.robolectric.Shadows.shadowOf

/** Has the device say it is a television. Before the activity opens, which is when the app asks. */
internal fun becomeTelevision() {
    val application = ApplicationProvider.getApplicationContext<Application>()
    shadowOf(application.packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
    // A television has no touchscreen, and a control takes the remote only
    // outside touch mode.
    InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
}
