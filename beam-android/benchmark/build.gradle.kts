plugins {
    id("beam.android.test")
    alias(libs.plugins.androidx.baselineprofile)
}

// The macrobenchmarks (#535): cold startup (`StartupTimingMetric`) and the
// library grid's frames (`FrameTimingMetric`), timed on the release app as
// R8 shrinks it, with the baseline profile `:baselineprofile` generates.
// `mise run android:benchmark` runs them against the stack the scroll signs in
// to and holds the results to NFR-309's budgets.
//
// The baseline profile plugin here only gives this module the `benchmarkRelease`
// build type `:app` gains from the same plugin, so the two are built and
// installed as a pair; it generates nothing.
android {
    namespace = "dev.beam.android.benchmark"
}

baselineProfile {
    useConnectedDevices = true
}

dependencies {
    implementation(projects.benchmark.journeys)
    implementation(libs.androidx.test.ext.junit)
    implementation(libs.androidx.test.runner)
}
