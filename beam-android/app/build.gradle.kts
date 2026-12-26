import com.github.triplet.gradle.androidpublisher.ReleaseStatus
import com.github.triplet.gradle.androidpublisher.ResolutionStrategy

plugins {
    id("beam.android.application")
    id("beam.android.compose")
    id("beam.android.hilt")
    // The explore screen a library opens pages through the core's
    // `CursorPager`, so a test navigating to it reaches the core.
    id("beam.android.nativecore")
    alias(libs.plugins.kotlin.serialization)
    id("beam.android.pitest")
    // The list-detail layouts are laid out by the app's navigation host, so
    // their tablet references are recorded here rather than in a feature (#533).
    id("beam.android.screenshot")
    alias(libs.plugins.play.publisher)
    // Ships the baseline profile `:baselineprofile` generates (#535), and
    // adds the `benchmarkRelease` and `nonMinifiedRelease` build types the
    // benchmarks and the generator install.
    alias(libs.plugins.androidx.baselineprofile)
}

// Gradle Play Publisher, for `android:publish:internal` alone. It reads the
// service account's JSON key from ANDROID_PUBLISHER_CREDENTIALS, which only the
// release workflow sets, and uploads the bundle `android:release` already
// built and signed -- the one attached to the GitHub Release -- rather than
// building a second. Play reads the R8 mapping and the native symbols from that
// bundle's metadata, so nothing else is uploaded.
//
// A version code Play already has is skipped rather than refused, so a release
// whose listing upload failed after its bundle can be run again. A code belongs
// to one version (`versionCodeFor`), so what Play has is that same release.
play {
    track.set("internal")
    defaultToAppBundles.set(true)
    resolutionStrategy.set(ResolutionStrategy.IGNORE)
    releaseStatus.set(
        providers
            .environmentVariable(
                "PLAY_RELEASE_STATUS",
            ).orElse("")
            .map { ReleaseStatus.valueOf(playReleaseStatus(it)) },
    )
}

android {
    namespace = "dev.beam.android"

    defaultConfig {
        applicationId = "dev.beam.android"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
}

// The release build packages the committed profile in
// src/release/generated/baselineProfiles/, which `mise run android:baselineprofile`
// regenerates on a device against the stack the browse journey signs in to.
// Never during a build: `android:release` and the release workflow have
// neither a device nor a stack.
baselineProfile {
    automaticGenerationDuringBuild = false
    saveInSrc = true
}

// The build types the plugin derives from release for the generator and the
// benchmarks are installed on a device, so they have to be signed by
// something. Release is signed only where the four BEAM_ANDROID_* values are
// set; these take the debug key everywhere, which no store ever sees. Run
// after the plugin's own `finalizeDsl`, which is where it creates them.
androidComponents {
    finalizeDsl { extension ->
        listOf("benchmarkRelease", "nonMinifiedRelease").forEach { name ->
            extension.buildTypes.findByName(name)?.signingConfig = extension.signingConfigs.getByName("debug")
        }
    }
}

// Play's "What's new" for this version, from the section release-please wrote
// in CHANGELOG.md, as the fastlane changelog named for its version code.
// `mise run android:play:changelog` runs it; see that task for when.
tasks.register<PlayChangelogTask>("playChangelog") {
    val productVersion = checkNotNull(android.defaultConfig.versionName)
    changelog.set(rootProject.layout.projectDirectory.file("../CHANGELOG.md"))
    this.productVersion.set(productVersion)
    releaseUrl.set("https://github.com/justin13888/beam/releases/tag/v$productVersion")
    output.set(
        rootProject.layout.projectDirectory.file(
            "fastlane/metadata/android/en-US/changelogs/${checkNotNull(android.defaultConfig.versionCode)}.txt",
        ),
    )
}

// Play's store screenshots, from the screenshot matrix's store-size content
// references (ScreenshotMatrix.StoreVariants): the eight screens a viewer
// uses, in the order the listing shows them, on a phone and on a tablet. Play
// takes at most eight of each. Admin and sign-in are left out; the listing
// sells watching, not administering. Each of these screens' screenshot tests
// asks the matrix for its store cases. `mise run android:play:screenshots`
// runs it after a re-record.
val storeScreens = listOf("home", "libraries", "explore", "detail", "player", "downloads", "history", "settings")
tasks.register<PlayScreenshotsTask>("playScreenshots") {
    features.set(rootProject.layout.projectDirectory.dir("feature"))
    phone.set(storeScreens.map { "$it-content-store-phone" })
    tablet.set(storeScreens.map { "$it-content-store-tablet" })
    images.set(rootProject.layout.projectDirectory.dir("fastlane/metadata/android/en-US/images"))
}

// Play's icon, feature graphic and screenshots, from what the emulator run
// behind `mise run android:play:assets` captured: checked against Play's rules,
// re-encoded, and put in place of the last set with a manifest naming the
// commit they are of. scripts/play-assets.sh passes the properties.
tasks.register<PlayAssetsTask>("playAssets") {
    captures.set(layout.buildDirectory.dir("outputs/play-captures"))
    commit.set(providers.gradleProperty("beamPlayCommit"))
    systemImage.set(providers.gradleProperty("beamPlaySystemImage"))
    productVersion.set(checkNotNull(android.defaultConfig.versionName))
    images.set(rootProject.layout.projectDirectory.dir(providers.gradleProperty("beamPlayImages")))
}

// What `android:publish:internal` sends Play besides the bundle (#555): the
// listing text, the store screenshots and this version's "What's new", taken
// from the fastlane metadata. That tree stays the one source -- F-Droid reads
// it too -- so nothing is committed in Gradle Play Publisher's own layout.
// This task lays the fastlane files out in that layout in src/release/play,
// the release variant's directory the plugin reads (it reads only
// src/<source set>/play, and takes no other path), which is gitignored and
// rewritten whole before every resource pass.
//
// The notes are changelogs/<versionCode>.txt. Where that file is not
// committed, `playChangelog` writes it from CHANGELOG.md first, so a release
// whose notes nobody committed on the release-please branch still has them.
// The existence check is a configuration input the configuration cache
// records, so committing the file later is picked up.
//
// Sent as the release notes' `default.txt` rather than `internal.txt`, so a
// change of `play.track` does not silently drop them. Play's 10-inch tablet
// screenshots are Gradle Play Publisher's `large-tablet-screenshots`; its
// `tablet-screenshots` are the 7-inch ones.
val fastlaneListing = rootProject.layout.projectDirectory.dir("fastlane/metadata/android/en-US")
val releaseNotesFile = fastlaneListing.file("changelogs/${checkNotNull(android.defaultConfig.versionCode)}.txt")
val playChangelog = tasks.named<PlayChangelogTask>("playChangelog")
val playListing =
    tasks.register<Sync>("playListing") {
        description = "Lay the fastlane listing out as Gradle Play Publisher reads it"
        into(layout.projectDirectory.dir("src/release/play"))
        from(fastlaneListing) {
            include("title.txt", "short_description.txt", "full_description.txt")
            rename("short_description.txt", "short-description.txt")
            rename("full_description.txt", "full-description.txt")
            into("listings/en-US")
        }
        from(fastlaneListing.dir("images/phoneScreenshots")) {
            into("listings/en-US/graphics/phone-screenshots")
        }
        from(fastlaneListing.dir("images/tenInchScreenshots")) {
            into("listings/en-US/graphics/large-tablet-screenshots")
        }
        from(if (releaseNotesFile.asFile.exists()) releaseNotesFile else playChangelog.flatMap { it.output }) {
            rename { "default.txt" }
            into("release-notes/en-US")
        }
    }
// Registered by the plugin once the variants exist, hence by name and lazily.
tasks.named { it == "generateReleasePlayResources" }.configureEach { dependsOn(playListing) }

// The Play listing's own tests (PlayListingTest, PlayStoreScreenshotsTest)
// read what Play Console is given outside the binary -- the fastlane metadata,
// the data-safety answers and the store screenshots' matrix references -- and
// the release variant's merged manifest, which is the one Play
// derives the app's permissions from: a library can add a permission the
// app's own manifest never names. Declared as inputs so an edit to any of
// them re-runs the test rather than leaving a cached pass.
androidComponents {
    onVariants(selector().withBuildType("release")) { variant ->
        val mergedManifest = variant.artifacts.get(com.android.build.api.artifact.SingleArtifact.MERGED_MANIFEST)
        val playMetadata =
            rootProject.layout.projectDirectory
                .dir("fastlane/metadata/android")
                .asFile
        val dataSafetyAnswers =
            rootProject.layout.projectDirectory.asFile.parentFile
                .resolve("docs/android/data-safety.md")
        val features = rootProject.layout.projectDirectory.dir("feature")
        val storeReferences = fileTree(features) { include("*/src/test/screenshots/*-store-*.png") }
        tasks.withType<Test>().configureEach {
            inputs
                .file(
                    mergedManifest,
                ).withPropertyName("playReleaseManifest")
                .withPathSensitivity(PathSensitivity.NONE)
            inputs.dir(playMetadata).withPropertyName("playMetadata").withPathSensitivity(PathSensitivity.RELATIVE)
            inputs.file(dataSafetyAnswers).withPropertyName("playDataSafety").withPathSensitivity(PathSensitivity.NONE)
            inputs
                .files(
                    storeReferences,
                ).withPropertyName("playStoreReferences")
                .withPathSensitivity(PathSensitivity.RELATIVE)
            // Passed as arguments of a provider rather than as system
            // properties, which Gradle would treat as inputs: an absolute path
            // in the cache key gives every checkout its own test cache entry.
            // The files' contents are the inputs, declared above.
            jvmArgumentProviders.add(
                // An object rather than a lambda: Gradle cannot fingerprint a
                // lambda's implementation and would stop caching the task.
                object : CommandLineArgumentProvider {
                    override fun asArguments() =
                        listOf(
                            "-Dbeam.play.releaseManifest=${mergedManifest.get().asFile.absolutePath}",
                            "-Dbeam.play.metadata=${playMetadata.absolutePath}",
                            "-Dbeam.play.dataSafety=${dataSafetyAnswers.absolutePath}",
                            "-Dbeam.play.features=${features.asFile.absolutePath}",
                        )
                },
            )
        }
    }
}

// The shell's view-model test runs under Robolectric, and the API level it can
// run is pinned once for every module in this shared file. Configured through
// the typed DSL, as in core/media.
configure<com.android.build.api.dsl.ApplicationExtension> {
    sourceSets.getByName("test").resources.srcDir(
        rootProject.layout.projectDirectory.dir("gradle/robolectric"),
    )
}

dependencies {
    implementation(projects.core.model)
    implementation(projects.core.ffi)
    implementation(projects.core.designsystem)
    implementation(projects.core.ui)
    implementation(projects.core.media)

    implementation(projects.feature.auth)
    implementation(projects.feature.home)
    implementation(projects.feature.libraries)
    implementation(projects.feature.explore)
    implementation(projects.feature.detail)
    implementation(projects.feature.player)
    implementation(projects.feature.downloads)
    implementation(projects.feature.history)
    implementation(projects.feature.settings)
    implementation(projects.feature.admin)

    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.core.splashscreen)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.navigation3.runtime)
    implementation(libs.androidx.navigation3.ui)
    implementation(libs.androidx.lifecycle.viewmodel.navigation3)
    implementation(libs.androidx.hilt.navigation.compose)
    implementation(libs.androidx.compose.material3.adaptive.navigation.suite)
    // Libraries and settings lay their detail beside the list on wide windows.
    implementation(libs.androidx.compose.material3.adaptive.navigation3)
    implementation(libs.kotlinx.serialization.json)
    // Coil loads artwork through the same authenticated client the API uses,
    // so the app needs to name it. See BeamApplication.
    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)
    implementation(libs.okhttp)
    implementation(libs.androidx.glance.appwidget)
    // Installs the baseline profile on first launch where Play's cloud
    // profiles never reach -- the sideloaded APK on the GitHub Release -- and
    // is what lets the benchmarks install it on demand.
    implementation(libs.androidx.profileinstaller)
    baselineProfile(projects.baselineprofile)

    testImplementation(projects.core.testing)
    // Renders the widget's Glance composition in a unit test, without a host.
    testImplementation(libs.androidx.glance.appwidget.testing)
    // The shell's navigation tests launch the real activity under Hilt, with
    // the core's modules replaced by the `:core:testing` fakes. The test
    // component is generated by a KSP round over the test sources.
    testImplementation(libs.hilt.android.testing)
    kspTest(libs.hilt.compiler)

    // The end-to-end journeys (`android:e2e`, src/androidTest): the real app,
    // its real Hilt graph and core, on a device against the real server
    // stack. Compose UI test for the app's own screens, UiAutomator for what
    // is the system's -- the home screen, the media keys, the network.
    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.espresso.core)
    androidTestImplementation(libs.androidx.test.uiautomator)
    // Approving the device sign-in at Dex, shared with `:benchmark:journeys`.
    androidTestImplementation(projects.testing.dex)
}
