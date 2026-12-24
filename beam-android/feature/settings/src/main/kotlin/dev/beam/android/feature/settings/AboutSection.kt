package dev.beam.android.feature.settings

import android.content.Context
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.component.SectionHeader

/** What to name in a bug report: the app's version and the server's. */
internal fun LazyListScope.aboutItems(
    appVersion: String,
    serverVersion: String?,
) {
    item(key = "about-header") { SectionHeader(title = stringResource(R.string.settings_about)) }
    item(key = "app-version") {
        ListItem(
            headlineContent = { Text(stringResource(R.string.settings_app_version)) },
            supportingContent = { Text(appVersion) },
        )
    }
    item(key = "server-version") {
        ListItem(
            headlineContent = { Text(stringResource(R.string.settings_server_version)) },
            supportingContent = { Text(serverVersion ?: stringResource(R.string.settings_server_version_unknown)) },
        )
    }
}

/** The version of the installed app. */
@Composable
internal fun installedVersion(): String {
    val context = LocalContext.current
    return remember(context) { context.installedVersion() }
}

/**
 * Read from the package manager, because `BuildConfig` in this module would be
 * the module's own. Every Beam build names a version, so the fallback is for
 * the platform's nullable type alone.
 */
internal fun Context.installedVersion(): String = packageManager.getPackageInfo(packageName, 0).versionName.orEmpty()
