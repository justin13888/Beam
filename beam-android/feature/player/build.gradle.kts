plugins {
    id("beam.android.feature")
    id("beam.android.pitest")
    // The screen tests record each screen at the largest font scale (#531).
    id("beam.android.screenshot")
}

android {
    namespace = "dev.beam.android.feature.player"
}

dependencies {
    // Only the modules that actually play or download depend on Media3. Adding
    // it to the feature convention would put ExoPlayer on the compile
    // classpath of admin and the browsing screens, which have no use for it.
    implementation(projects.core.media)
    // The video surface itself. Only the player screen renders one.
    implementation(libs.androidx.media3.ui)
    // Its Cast button, and the dialogs that choose a television.
    implementation(libs.androidx.media3.cast)
    // Scrub previews: sheets fetched as artwork is, by the app's image loader.
    implementation(libs.coil.compose)
    // The window's posture, for the tabletop layout on a half-open foldable.
    implementation(libs.androidx.compose.material3.adaptive)

    // Folds the test's window half-open while the route is shown, so the
    // re-layout is driven through `currentWindowAdaptiveInfo` itself.
    testImplementation(libs.androidx.window.testing)
}
