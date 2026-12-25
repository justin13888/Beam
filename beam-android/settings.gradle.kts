pluginManagement {
    // Convention plugins live in an included build so every module shares one
    // AGP/Kotlin/Compose configuration. Without this the same twenty lines get
    // copied into a dozen build files and drift apart one module at a time.
    includeBuild("build-logic")
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        // Google's mirror of Maven Central, before the portal: Central answers
        // CI's shared runner addresses with 429, which Gradle takes as a failure
        // rather than a reason to ask the next repository, and the portal
        // redirects there for what it does not host. What the mirror lacks is a
        // 404, and falls through. Central itself is left out: Gradle Play
        // Publisher's marker is only on the portal, so Central would be asked
        // for it, and could answer 429, on every cold build.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    // Modules may not declare their own repositories: one place decides where
    // artifacts come from, which is the same reasoning ADR-0009 applies to
    // commands.
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}

rootProject.name = "beam-android"

enableFeaturePreview("TYPESAFE_PROJECT_ACCESSORS")

include(":app")

include(":core:model")
include(":core:ffi")
include(":core:designsystem")
include(":core:ui")
include(":core:media")
include(":core:testing")

include(":feature:auth")
include(":feature:home")
include(":feature:libraries")
include(":feature:explore")
include(":feature:detail")
include(":feature:player")
include(":feature:downloads")
include(":feature:history")
include(":feature:settings")
include(":feature:admin")

// Beam's own Android Lint checks, run by every Android module's lint.
include(":lint")

// The release build's baseline profile and the macrobenchmarks that measure
// it (#535), both instrumented test modules aimed at `:app`. `:benchmark:journeys`
// is what the viewer does in both -- start the app, sign in, scroll a library --
// written once so the profile is generated from the same journeys the
// benchmarks time. `mise run android:benchmark` runs them.
include(":baselineprofile")
include(":benchmark")
include(":benchmark:journeys")

// Signing in at Dex as the person at a browser would, shared by the
// end-to-end journeys and `:benchmark:journeys` so the flow has one copy.
include(":testing:dex")

// The end-to-end journey behind a private authority and a TLS client
// certificate (#562), in an APK of its own: it owns the device while it runs,
// to install the certificates, and it kills the app.
include(":testing:certificates")
