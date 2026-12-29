plugins {
    id("beam.android.library")
    id("beam.android.hilt")
    alias(libs.plugins.kotlin.serialization)
    id("beam.android.pitest")
    // The player reads the core's part timeline and constants.
    id("beam.android.nativecore")
}

android {
    namespace = "dev.beam.android.core.media"
}

// The download tests run under Robolectric, and the API level it can run is
// pinned once for every module in this shared file. Configured through the
// typed DSL because the generated `android` accessor still names AGP's removed
// source-set type.
configure<com.android.build.api.dsl.LibraryExtension> {
    sourceSets.getByName("test").resources.srcDir(
        rootProject.layout.projectDirectory.dir("gradle/robolectric"),
    )
}

dependencies {
    api(projects.core.model)
    implementation(projects.core.ffi)
    // `UiText.resolve`: the lock screen shows the request's subtitle, which
    // the screen that started playback phrased as a `UiText`.
    implementation(projects.core.ui)

    api(libs.androidx.media3.exoplayer)
    api(libs.androidx.media3.session)
    api(libs.androidx.media3.common)
    // Playback's data sources run on OkHttp clients derived from one shared
    // base, each built for the trust decision the core resolved and sent with
    // the session it resolved, so playback and the API agree about who the
    // user is and which certificate is acceptable.
    implementation(libs.androidx.media3.datasource.okhttp)
    // A Chromecast, driven as one more Media3 player.
    implementation(libs.androidx.media3.cast)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.okhttp)
    implementation(libs.kotlinx.coroutines.android)
    // A download's poster is kept in the app's own image loader, so the
    // downloads screen renders it offline from the entry it would read anyway.
    // That loader is built here, beside the HTTP stack that authenticates it.
    implementation(libs.coil.singleton)
    implementation(libs.coil.network.okhttp)

    testImplementation(projects.core.testing)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.okhttp.mockwebserver)
    testImplementation(libs.okhttp.tls)
    testImplementation(libs.androidx.media3.test.utils)
    testImplementation(libs.androidx.media3.test.utils.robolectric)
}
