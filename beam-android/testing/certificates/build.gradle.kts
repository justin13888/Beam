plugins {
    id("beam.android.test")
}

// The journey behind a private authority and a TLS client certificate (#562):
// `:app` driven from outside its process, as a viewer would, because the
// journey kills it and starts it again.
//
// The test APK makes itself the device's owner for as long as the journey
// runs. That is what lets it install the authority and the client's keys, and
// take one away in the middle, without a screen lock or Android's own
// certificate installer; the choice between them is still made in Android's
// real picker.
android {
    namespace = "dev.beam.android.testing.certificates"
}

dependencies {
    implementation(libs.androidx.test.ext.junit)
    implementation(libs.androidx.test.runner)
    implementation(libs.androidx.test.uiautomator)
    // Approving a device sign-in at Dex, as the other journeys do.
    implementation(projects.testing.dex)
}
