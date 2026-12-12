plugins {
    id("beam.android.feature")
    id("beam.android.pitest")
    // The screen tests record each screen at the largest font scale (#531).
    id("beam.android.screenshot")
}

android {
    namespace = "dev.beam.android.feature.libraries"
}
