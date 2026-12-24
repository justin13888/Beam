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
 * A monotonically increasing integer derived from the semantic version:
 * `major * 1000000 + minor * 10000 + patch * 100 + n`, where `n` is the number
 * of an `-rc.N` pre-release, or 99 for a final release.
 *
 * Android orders installs by `versionCode` alone and refuses a downgrade, and
 * Play refuses an upload whose code it has seen. So every release candidate
 * needs a code of its own, below the final release it leads to: 0.2.0-rc.1 is
 * 20001, 0.2.0-rc.2 is 20002 and 0.2.0 is 20099.
 *
 * Anything that would break that order fails the build: a suffix other than
 * `-rc.1` to `-rc.98`, and a minor or patch above 99.
 */
internal fun versionCodeFor(version: String): Int {
    val match =
        requireNotNull(PRODUCT_VERSION.matchEntire(version)) {
            "version.txt should hold X.Y.Z or X.Y.Z-rc.N, found: $version"
        }
    val (major, minor, patch) =
        match.destructured
            .toList()
            .take(3)
            .map { it.toInt() }
    val candidate = match.groups[4]?.value?.toInt()
    require(minor <= 99 && patch <= 99) { "minor and patch must be at most 99, found: $version" }
    require(candidate == null || candidate in 1..98) { "a release candidate is rc.1 to rc.98, found: $version" }
    val code = major * 1_000_000L + minor * 10_000 + patch * 100 + (candidate ?: FINAL_RELEASE)
    require(
        code <= PLAY_MAX_VERSION_CODE,
    ) { "Play takes no version code above $PLAY_MAX_VERSION_CODE, found: $version" }
    return code.toInt()
}

private val PRODUCT_VERSION = Regex("""(\d{1,4})\.(\d{1,4})\.(\d{1,4})(?:-rc\.(\d{1,4}))?""")

/** Sorts a final release above its 98 possible release candidates. */
private const val FINAL_RELEASE = 99

private const val PLAY_MAX_VERSION_CODE = 2_100_000_000L

/**
 * The status Play gives the uploaded release, as Gradle Play Publisher's
 * `ReleaseStatus` names it, from the `PLAY_RELEASE_STATUS` repository variable.
 *
 * `COMPLETED` when unset or empty -- GitHub Actions expands a variable that
 * does not exist to the empty string -- and `DRAFT` while the app itself is
 * still a draft in Play Console, since Play then refuses a completed release.
 * The other two statuses need a rollout fraction, which nothing here sets.
 */
fun playReleaseStatus(value: String?): String {
    val status =
        value
            .orEmpty()
            .trim()
            .uppercase()
            .ifEmpty { "COMPLETED" }
    require(status == "COMPLETED" || status == "DRAFT") {
        "PLAY_RELEASE_STATUS must be COMPLETED or DRAFT, found: $value"
    }
    return status
}
