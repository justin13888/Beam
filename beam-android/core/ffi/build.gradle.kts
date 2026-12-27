import com.android.build.api.variant.LibraryAndroidComponentsExtension
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.InputFile
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.api.tasks.TaskProvider
import org.gradle.process.ExecOperations
import javax.inject.Inject

plugins {
    id("beam.android.library")
    id("beam.android.hilt")
    id("beam.android.pitest")
}

android {
    namespace = "dev.beam.android.core.ffi"
}

/**
 * The repository root, which is where the mise tasks are defined.
 *
 * ADR-0009 makes mise the single source of truth for every command CI, the
 * git hooks, and a human runs. These tasks therefore shell out to `mise run`
 * rather than restating the cargo invocation, so there is exactly one
 * definition of how the core is built -- while still declaring real inputs and
 * outputs, so Gradle's up-to-date checks and build cache still work.
 */
val repoRoot: java.io.File = rootProject.layout.projectDirectory.asFile.parentFile

@CacheableTask
abstract class MiseTask
    @Inject
    constructor(
        private val execOperations: ExecOperations,
    ) : DefaultTask() {
        @get:Internal
        abstract val workingDirectory: DirectoryProperty

        @get:Input
        abstract val miseTask: Property<String>

        /**
         * Environment for the task, which is how the cargo profile is selected.
         *
         * An `@Input` rather than `@Internal`: the profile changes the bytes of
         * the output, so a build that switches profile must not be considered
         * up to date against the other profile's artifacts.
         */
        @get:Input
        abstract val environment: MapProperty<String, String>

        /** The core's sources; a change here invalidates the output. */
        @get:InputDirectory
        @get:PathSensitive(PathSensitivity.RELATIVE)
        abstract val coreSources: DirectoryProperty

        /** The vendored contract the client is generated from. */
        @get:InputFile
        @get:PathSensitive(PathSensitivity.RELATIVE)
        abstract val manifest: RegularFileProperty

        @get:OutputDirectory
        abstract val outputDirectory: DirectoryProperty

        @TaskAction
        fun run() {
            execOperations.exec {
                workingDir = workingDirectory.get().asFile
                environment(this@MiseTask.environment.get())
                commandLine("mise", "run", miseTask.get())
            }
        }
    }

// The core is built from beam-demux as well (ADR-0025), so a change there
// invalidates every output above it.
tasks.withType<MiseTask>().configureEach {
    inputs
        .dir(
            File(repoRoot, "beam-demux/src"),
        ).withPropertyName("demuxSources")
        .withPathSensitivity(PathSensitivity.RELATIVE)
    inputs
        .file(
            File(repoRoot, "beam-demux/Cargo.toml"),
        ).withPropertyName("demuxManifest")
        .withPathSensitivity(PathSensitivity.RELATIVE)
}

val uniffiBindgen =
    tasks.register<MiseTask>("uniffiBindgen") {
        group = "beam"
        description = "Generate the Kotlin bindings for beam-client-core"
        workingDirectory.set(repoRoot)
        miseTask.set("core:bindgen")
        coreSources.set(File(repoRoot, "beam-client-core/src"))
        manifest.set(File(repoRoot, "beam-client-core/Cargo.toml"))
        outputDirectory.set(layout.buildDirectory.dir("generated/uniffi"))
    }

/**
 * The core built for this machine, which the JVM unit tests load through the
 * generated bindings over JNA (issue #355).
 *
 * Its own task and output directory rather than a path into `target/`: the
 * output is what Gradle caches, so a test run restored from the build cache
 * still has a library to load.
 */
val hostCoreLibrary =
    tasks.register<MiseTask>("hostCoreLibrary") {
        group = "beam"
        description = "Build beam-client-core for this machine, for the JVM unit tests"
        workingDirectory.set(repoRoot)
        miseTask.set("core:host")
        coreSources.set(File(repoRoot, "beam-client-core/src"))
        manifest.set(File(repoRoot, "beam-client-core/Cargo.toml"))
        val out = layout.buildDirectory.dir("hostLib")
        environment.set(mapOf("BEAM_HOST_LIB_DIR" to out.get().asFile.absolutePath))
        outputDirectory.set(out)
    }

// Every unit test can reach the native core: JNA searches `jna.library.path`
// before the system's, so the bindings find the host library the task above
// built, and only that one.
tasks.withType<Test>().configureEach {
    val library = hostCoreLibrary.flatMap { it.outputDirectory }
    inputs.dir(library).withPropertyName("hostCoreLibrary").withPathSensitivity(PathSensitivity.NONE)
    systemProperty("jna.library.path", library.get().asFile.absolutePath)
}

// PIT runs the same tests in JVMs of its own, which see none of the Test
// task's system properties: without this its baseline run fails on the
// native tests and the advisory mutation run reports nothing for the module.
extensions.configure<pl.droidsonroids.gradle.pitest.PitestPluginExtension> {
    jvmArgs.add(
        hostCoreLibrary.map { "-Djna.library.path=${it.outputDirectory.get().asFile.absolutePath}" },
    )
}
tasks.matching { it.name.startsWith("pitest") }.configureEach { dependsOn(hostCoreLibrary) }

/**
 * Cross-compile the core, at the profile the variant needs.
 *
 * Registered per variant rather than once, which is load-bearing: a single
 * task would build one profile for both, and `./gradlew assembleRelease` would
 * package the debug library -- an unstripped ~83 MB `.so` per ABI, and only
 * the emulator's x86_64, so the APK would be an order of magnitude too large
 * and would crash on an actual phone. Only the `android:release` mise task set
 * the profile before, so the trap was live for anyone invoking Gradle
 * directly.
 *
 * The output directory is per profile too, since cargo-ndk overwrites only the
 * ABIs it builds and would otherwise leave the other profile's libraries in
 * place to be packaged.
 */
fun registerCargoNdk(variantName: String): TaskProvider<MiseTask> {
    val isRelease = variantName.equals("release", ignoreCase = true)
    val profile = if (isRelease) "release" else "debug"

    return tasks.register<MiseTask>("cargoNdk${variantName.replaceFirstChar(Char::uppercase)}") {
        group = "beam"
        description = "Cross-compile beam-client-core into jniLibs ($profile)"
        workingDirectory.set(repoRoot)
        miseTask.set("core:android")
        coreSources.set(File(repoRoot, "beam-client-core/src"))
        manifest.set(File(repoRoot, "beam-client-core/Cargo.toml"))
        environment.set(
            mapOf(
                "BEAM_CARGO_PROFILE" to profile,
                "BEAM_JNI_LIBS_DIR" to
                    layout.buildDirectory
                        .dir("jniLibs/$profile")
                        .get()
                        .asFile.absolutePath,
            ),
        )
        outputDirectory.set(layout.buildDirectory.dir("jniLibs/$profile"))
    }
}

// Generated sources go through the variant API rather than the source-set DSL:
// AGP refuses a Provider there, and this way the wiring carries the task
// dependency with it instead of relying on a manual dependsOn.
extensions.configure<LibraryAndroidComponentsExtension> {
    onVariants { variant ->
        variant.sources.java?.addGeneratedSourceDirectory(
            uniffiBindgen,
            MiseTask::outputDirectory,
        )
        variant.sources.jniLibs?.addGeneratedSourceDirectory(
            registerCargoNdk(variant.name),
            MiseTask::outputDirectory,
        )
    }
}

dependencies {
    api(projects.core.model)

    // UniFFI's Kotlin bindings reach the .so through JNA.
    implementation(variantOf(libs.jna) { artifactType("aar") })
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.datastore.preferences)

    testImplementation(libs.junit)
    // The viewer's own servers, for what the demo must leave alone.
    testImplementation(projects.core.testing)
    testImplementation(libs.kotlinx.coroutines.test)
    // The DataStore-backed stores and the device profile run under
    // Robolectric: `android.util.Base64` and `MediaCodecList` are platform.
    testImplementation(libs.robolectric)
    // A server that asks for a client certificate, over certificates made as
    // the test runs, for the core to meet through `AndroidPlatformTls`.
    testImplementation(libs.okhttp.mockwebserver)
    testImplementation(libs.okhttp.tls)
    // The plain jar, beside the AAR above, for the desktop `jnidispatch` it
    // carries: the AAR packages JNA's dispatcher for Android ABIs only, and
    // the JVM tests that load the host core run on this machine.
    testImplementation(libs.jna)
}

// The API level Robolectric can run is pinned once for every module, in this
// shared file. Configured through the typed DSL, as in core/media.
configure<com.android.build.api.dsl.LibraryExtension> {
    sourceSets.getByName("test").resources.srcDir(
        rootProject.layout.projectDirectory.dir("gradle/robolectric"),
    )
}
