plugins {
    id("beam.android.library")
}

// Signing in at Dex as the person at a browser would (#535): the device-code
// approval and the client that trusts the stack's one certificate. Shared by
// the end-to-end journeys (`:app`'s androidTest) and `:benchmark:journeys`,
// which sign in to the same stack, so Dex's flow -- and the dexidp/dex#4571
// callback fix inside it -- has one copy to keep right.
android {
    namespace = "dev.beam.android.testing.dex"
}

dependencies {
    // `stackClient` hands its callers an OkHttp client.
    api(libs.okhttp)
    // `InstrumentationRegistry`, for the arguments the script passes.
    implementation(libs.androidx.test.runner)
}
