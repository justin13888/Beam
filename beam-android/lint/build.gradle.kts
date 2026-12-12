plugins {
    id("beam.jvm.library")
}

// Beam's own Android Lint checks. Every Android module runs them through
// `lintChecks` (KotlinAndroid.kt), so a check here is enforced by the same
// `lintDebug` that `mise run android:lint` already runs, with warnings as
// errors.
dependencies {
    // Provided by the lint that loads the checks, never packaged with them.
    compileOnly(libs.lint.api)
    compileOnly(libs.lint.checks)

    testImplementation(libs.junit)
    testImplementation(libs.lint.api)
    testImplementation(libs.lint.checks)
    testImplementation(libs.lint.cli)
    testImplementation(libs.lint.tests)
}
