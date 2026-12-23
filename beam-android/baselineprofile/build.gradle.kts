plugins {
    id("beam.android.test")
    alias(libs.plugins.androidx.baselineprofile)
}

// Generates the baseline profile the release build ships (#535), from the
// startup and browse journeys in `:benchmark:journeys`. `:app` consumes it
// (`baselineProfile(projects.baselineprofile)`), and
// `mise run android:baselineprofile` regenerates it into
// app/src/release/generated/baselineProfiles/, which is committed: a release
// build packages the committed profile and never needs a device to.
android {
    namespace = "dev.beam.android.baselineprofile"
}

baselineProfile {
    // The device `scripts/android-e2e.sh` boots or finds, with the stack it
    // started for the browse journey to sign in to. A Gradle-managed device
    // would be a second emulator with no stack to reach.
    useConnectedDevices = true
}

dependencies {
    implementation(projects.benchmark.journeys)
    implementation(libs.androidx.test.ext.junit)
    implementation(libs.androidx.test.runner)
}
