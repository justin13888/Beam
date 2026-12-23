plugins {
    id("beam.android.library")
}

// What the viewer does in the baseline profile's generators and in the
// macrobenchmarks alike (#535): start the app, sign in, scroll a library.
// Written once, so the profile is generated from the very journeys the
// benchmarks time -- a profile from one journey measured against another
// would prove nothing about either.
android {
    namespace = "dev.beam.android.benchmark.journeys"
}

dependencies {
    // The journeys are `MacrobenchmarkScope` extensions driven through
    // UiAutomator, so both are part of what this module hands its users.
    api(libs.androidx.benchmark.macro.junit4)
    api(libs.androidx.test.uiautomator)
    // `InstrumentationRegistry`, for the arguments the script passes.
    implementation(libs.androidx.test.runner)
    // Approving a device sign-in at Dex, as the person at a browser would --
    // the same flow the end-to-end journeys use.
    implementation(projects.testing.dex)
}
