plugins {
    id("beam.android.library")
    id("beam.android.compose")
    // `Format.resolution` is the core's rule.
    id("beam.android.nativecore")
}

android {
    namespace = "dev.beam.android.core.ui"
}

dependencies {
    api(projects.core.designsystem)
    api(projects.core.model)
    // The core's records are the vocabulary these components render, so they
    // are part of this module's API rather than an implementation detail.
    api(projects.core.ffi)
    // The width classes the catalog grid counts its columns by.
    implementation(libs.androidx.compose.material3.adaptive)
    // The local network permission is asked for through the activity's
    // result registry (`LocalNetworkPermission.kt`).
    implementation(libs.androidx.activity.compose)

    testImplementation(libs.junit)
    // The labels made of words are string resources, so their tests read
    // them through real Android resources.
    testImplementation(libs.robolectric)
    // The permission request is composed, so its tests compose it.
    testImplementation(projects.core.testing)
}

// The API level Robolectric can run is pinned once for every module, in this
// shared file. Configured through the typed DSL, as in core/media.
configure<com.android.build.api.dsl.LibraryExtension> {
    sourceSets.getByName("test").resources.srcDir(
        rootProject.layout.projectDirectory.dir("gradle/robolectric"),
    )
}
