import com.android.build.api.dsl.TestExtension
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.kotlin.dsl.configure
import org.gradle.kotlin.dsl.dependencies

/**
 * An instrumented test module that drives `:app` from a process of its own:
 * `:baselineprofile` and `:benchmark` (#535).
 *
 * A `com.android.test` module is its own APK, aimed at the app through
 * `targetProjectPath`, so it shares the SDK levels, Java target and Lint
 * options every other module takes from [configureKotlinAndroid] rather than
 * restating them.
 */
class AndroidTestConventionPlugin : Plugin<Project> {
    override fun apply(target: Project) =
        with(target) {
            pluginManager.apply("com.android.test")

            extensions.configure<TestExtension> {
                configureKotlinAndroid(this)
                // The test APK drives the app on the device it targets; the
                // two have to agree on the platform they were built for.
                defaultConfig.targetSdk = version("targetSdk").toInt()
                targetProjectPath = ":app"
                defaultConfig.testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
                // The test APK instruments itself, not the app, so it lives
                // in a process of its own: a cold start kills the app, and an
                // instrumentation running inside it would die with it. It is
                // also why the app is measured as a viewer gets it, with no
                // test code loaded into it.
                experimentalProperties["android.experimental.self-instrumenting"] = true
            }

            dependencies {
                add("coreLibraryDesugaring", libs.findLibrary("android.desugarJdkLibs").get())
            }
        }
}
