plugins {
    id("beam.android.feature")
    id("beam.android.pitest")
    // The screen tests record each screen at the largest font scale (#531).
    id("beam.android.screenshot")
}

android {
    namespace = "dev.beam.android.feature.auth"
}

dependencies {
    // Forgetting a server from the sign-in screen deletes the downloads
    // fetched from it, and the downloads live in the Media3 module.
    implementation(projects.core.media)
    // Custom Tabs: sign-in in the viewer's own browser (#613).
    implementation(libs.androidx.browser)
}
