import com.android.build.api.dsl.ApplicationExtension
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.kotlin.dsl.configure
import org.gradle.kotlin.dsl.dependencies

/** Base configuration for the single application module. */
class AndroidApplicationConventionPlugin : Plugin<Project> {
    override fun apply(target: Project) =
        with(target) {
            pluginManager.apply("com.android.application")

            extensions.configure<ApplicationExtension> {
                configureKotlinAndroid(this)
                defaultConfig {
                    targetSdk = version("targetSdk").toInt()
                    // Read from version.txt rather than restated here. That is
                    // the file release-please's `simple` strategy already
                    // rewrites, so the app's version follows the single product
                    // version (ADR-0009) with nothing to keep in step by hand
                    // and no second place to forget.
                    val productVersion = productVersion()
                    versionName = productVersion
                    versionCode = versionCodeFor(productVersion)
                }

                // The NDK mise pins (ANDROID_NDK_HOME, beside the one cargo-ndk
                // compiles the core with), so the release build strips the
                // core and extracts its symbols with the same toolchain that
                // produced it, rather than AGP's default NDK -- which the
                // mise-owned SDK does not carry. Unset outside mise (an IDE
                // sync), where AGP's own resolution is left alone. The version
                // has to be named too: AGP checks ndkPath against its own
                // default ndkVersion, and on a mismatch packages the library
                // unstripped with no symbols extracted. It is read from the
                // NDK's own source.properties, so mise.toml stays the only
                // place the NDK is pinned.
                providers.environmentVariable("ANDROID_NDK_HOME").orNull?.let { ndkHome ->
                    ndkPath = ndkHome
                    ndkVersion = ndkRevision(ndkHome)
                }

                val releaseSigning = releaseSigning()
                if (releaseSigning != null) {
                    signingConfigs.create("release") {
                        storeFile = file(releaseSigning.keystorePath)
                        storePassword = releaseSigning.keystorePassword
                        keyAlias = releaseSigning.keyAlias
                        keyPassword = releaseSigning.keyPassword
                    }
                }

                buildTypes {
                    release {
                        // Unsigned when no keystore is configured, so `ci`
                        // and a contributor's `android:release` need no
                        // secret. Only the release workflow, and anyone who
                        // sets the four BEAM_ANDROID_* values, gets a build
                        // Play will accept.
                        if (releaseSigning != null) {
                            signingConfig = signingConfigs.getByName("release")
                        }
                        // Play vitals is the app's only crash reporting
                        // (ADR-0019), and it can only symbolicate a native
                        // frame in libbeam_client_core with the symbols the
                        // bundle carries. FULL keeps the line tables the
                        // release core is compiled with (`core:android`), not
                        // only the symbol table. The packaged library is still
                        // stripped; the symbols ride in the bundle's metadata
                        // and in native-debug-symbols.zip.
                        ndk.debugSymbolLevel = "FULL"
                        isMinifyEnabled = true
                        isShrinkResources = true
                        proguardFiles(
                            getDefaultProguardFile("proguard-android-optimize.txt"),
                            "proguard-rules.pro",
                        )
                    }
                    debug {
                        // Both build types are installable side by side, so a
                        // debug build never overwrites a release one on a device
                        // being used to compare them.
                        applicationIdSuffix = ".debug"
                        versionNameSuffix = "-debug"
                        // The en-XA (accented, ~30% longer) and ar-XB
                        // (mirrored, right-to-left) pseudo-locales, selectable
                        // in a debug build's language settings, so truncation
                        // and RTL layout are exercised without a translation.
                        // Release builds leave them out: they are not
                        // languages anyone reads.
                        isPseudoLocalesEnabled = true
                    }
                }

                // Generated once per locale from the resources actually present,
                // so per-app language selection lists exactly what is translated.
                androidResources.generateLocaleConfig = true
            }

            dependencies {
                add("coreLibraryDesugaring", libs.findLibrary("android.desugarJdkLibs").get())
            }
        }
}

/** `Pkg.Revision` from an NDK's `source.properties`, which is its full version. */
private fun Project.ndkRevision(ndkHome: String): String {
    val properties =
        providers
            .fileContents(objects.fileProperty().fileValue(java.io.File(ndkHome, "source.properties")))
            .asText
            .get()
    return properties
        .lineSequence()
        .map { it.split('=', limit = 2) }
        .firstOrNull { it.size == 2 && it[0].trim() == "Pkg.Revision" }
        ?.get(1)
        ?.trim()
        ?: error("$ndkHome/source.properties names no Pkg.Revision")
}

/** The upload key the release build is signed with. Never committed. */
private class ReleaseSigning(
    val keystorePath: String,
    val keystorePassword: String,
    val keyAlias: String,
    val keyPassword: String,
)

/**
 * The release signing values, from the environment or, failing that, a Gradle
 * property of the same name (`~/.gradle/gradle.properties` or `-P`).
 *
 * All four or none. None is the normal case -- `ci`, and every contributor --
 * and yields an unsigned release build. Some but not all is a mistake, most
 * likely a secret missing from the release workflow, and it fails here rather
 * than quietly producing an unsigned bundle that Play then refuses.
 *
 * An empty value counts as unset: GitHub Actions expands a secret that does not
 * exist to the empty string. The keystore is a path, never inline content; the
 * release workflow decodes its base64 secret into a file first.
 */
private fun Project.releaseSigning(): ReleaseSigning? {
    fun value(name: String): String? =
        providers
            .environmentVariable(name)
            .orElse(providers.gradleProperty(name))
            .orNull
            ?.takeIf { it.isNotEmpty() }

    val keystorePath = value(KEYSTORE)
    val keystorePassword = value(KEYSTORE_PASSWORD)
    val keyAlias = value(KEY_ALIAS)
    val keyPassword = value(KEY_PASSWORD)

    val present =
        mapOf(
            KEYSTORE to keystorePath,
            KEYSTORE_PASSWORD to keystorePassword,
            KEY_ALIAS to keyAlias,
            KEY_PASSWORD to keyPassword,
        )
    val missing = present.filterValues { it == null }.keys
    if (missing.size == present.size) return null
    require(missing.isEmpty()) {
        "Release signing is partly configured: set all of ${present.keys.joinToString()} " +
            "or none of them. Missing: ${missing.joinToString()}."
    }
    require(file(keystorePath!!).isFile) { "$KEYSTORE names $keystorePath, which is not a file." }

    return ReleaseSigning(
        keystorePath = keystorePath,
        keystorePassword = keystorePassword!!,
        keyAlias = keyAlias!!,
        keyPassword = keyPassword!!,
    )
}

private const val KEYSTORE = "BEAM_ANDROID_KEYSTORE"
private const val KEYSTORE_PASSWORD = "BEAM_ANDROID_KEYSTORE_PASSWORD"
private const val KEY_ALIAS = "BEAM_ANDROID_KEY_ALIAS"
private const val KEY_PASSWORD = "BEAM_ANDROID_KEY_PASSWORD"

/** The single product version, from `version.txt` at the repository root. */
private fun Project.productVersion(): String =
    rootProject.layout.projectDirectory.asFile.parentFile
        .resolve("version.txt")
        .readText()
        .trim()

/**
 * A monotonically increasing integer derived from the semantic version.
 *
 * Android orders installs by `versionCode` alone and refuses a downgrade, so a
 * constant would make every build after the first unupgradable on a device --
 * and Play rejects an upload whose code has not increased. Encoding the
 * version as `major * 10000 + minor * 100 + patch` keeps the ordering the
 * semantic version already implies, and allows 100 patches and 100 minors per
 * step, which is far beyond anything this project will reach.
 *
 * A pre-release suffix is ignored deliberately: `1.2.0-rc.1` and `1.2.0` share
 * a code, so a release candidate can be replaced in place by the release.
 */
private fun versionCodeFor(version: String): Int {
    val parts = version.substringBefore('-').split('.')
    require(parts.size == 3) { "version.txt should hold a semantic version, found: $version" }
    val (major, minor, patch) = parts.map { it.toInt() }
    return major * 10_000 + minor * 100 + patch
}
