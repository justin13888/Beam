plugins {
    id("beam.android.library")
    id("beam.android.compose")
}

android {
    namespace = "dev.beam.android.core.testing"
}

dependencies {
    // Fakes implement the same interfaces production code depends on, so this
    // module needs them on its *main* source set rather than its test one.
    api(projects.core.model)
    api(projects.core.ffi)
    api(projects.core.designsystem)

    api(libs.junit)
    api(libs.robolectric)
    api(libs.roborazzi)
    api(libs.roborazzi.compose)
    api(libs.roborazzi.junit.rule)
    api(libs.roborazzi.accessibility.check)
    api(libs.turbine)
    api(libs.kotlinx.coroutines.test)
    api(libs.androidx.compose.ui.test.junit4)
    api(libs.androidx.test.ext.junit)
    // `PermissionPrompts` answers through an activity result registry.
    api(libs.androidx.activity.compose)

    // `setScreen` installs an image loader that never reaches the network, so
    // a poster fails to its placeholder at once rather than whenever a DNS
    // lookup for a fixture host gives up.
    implementation(libs.coil.singleton)
}

// The screen checks' own tests run under Robolectric, against the API level
// pinned once for every module, and in native graphics mode so the contrast
// checks read real pixels. Configured through the typed DSL, as in core/ui.
configure<com.android.build.api.dsl.LibraryExtension> {
    sourceSets.getByName("test").resources.srcDir(
        rootProject.layout.projectDirectory.dir("gradle/robolectric"),
    )
    testOptions.unitTests.all { test ->
        test.systemProperty("robolectric.graphicsMode", "NATIVE")
    }
}
