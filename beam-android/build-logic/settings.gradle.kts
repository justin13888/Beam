dependencyResolutionManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        // Google's mirror of Maven Central, first: Central answers CI's shared
        // runner addresses with 429, which Gradle takes as a failure rather than
        // a reason to ask the next repository. What the mirror lacks is a 404,
        // and falls through.
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
    // The included build shares the main build's catalog, so a version is
    // pinned once and the convention plugins cannot compile against a
    // different AGP than the modules they configure.
    versionCatalogs {
        create("libs") {
            from(files("../gradle/libs.versions.toml"))
        }
    }
}

rootProject.name = "build-logic"
include(":convention")
