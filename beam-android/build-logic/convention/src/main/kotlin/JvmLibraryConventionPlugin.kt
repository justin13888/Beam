import com.android.build.api.dsl.Lint
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.tasks.compile.JavaCompile
import org.gradle.jvm.toolchain.JavaLanguageVersion
import org.gradle.kotlin.dsl.configure
import org.gradle.kotlin.dsl.getByType
import org.gradle.kotlin.dsl.withType
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinJvmProjectExtension

/**
 * A pure-Kotlin module with no Android dependency.
 *
 * `:core:model` uses this so the domain types cannot accidentally reach for
 * `android.*`, and so they stay usable from a plain JVM test with no
 * Robolectric sandbox in the way.
 */
class JvmLibraryConventionPlugin : Plugin<Project> {
    override fun apply(target: Project) =
        with(target) {
            pluginManager.apply("org.jetbrains.kotlin.jvm")
            // Without Lint's own plugin a JVM module is an opaque jar to the
            // Android modules' `checkDependencies` Lint, so a warning in
            // `:core:model`'s sources could never fail `android:lint`. With
            // it, the app's `lintDebug` analyses this module's sources too,
            // under the same options as every Android module.
            pluginManager.apply("com.android.lint")
            configureLint(extensions.getByType<Lint>())

            extensions.configure<KotlinJvmProjectExtension> {
                jvmToolchain {
                    languageVersion.set(JavaLanguageVersion.of(25))
                }
                // The toolchain's own version otherwise, which is newer than
                // the bytecode the Android modules using this one compile to.
                compilerOptions {
                    jvmTarget.set(JvmTarget.JVM_21)
                }
                // Public API must be explicit about visibility and return types:
                // this module is a vocabulary other modules depend on, and an
                // accidentally-public helper becomes someone else's dependency.
                explicitApi()
            }
            tasks.withType<JavaCompile>().configureEach {
                options.release.set(21)
            }
        }
}
