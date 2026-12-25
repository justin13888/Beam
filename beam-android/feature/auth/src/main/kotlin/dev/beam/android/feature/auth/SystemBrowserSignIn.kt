package dev.beam.android.feature.auth

import android.content.ActivityNotFoundException
import android.content.Context
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.core.net.toUri
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.model.UiText
import dev.beam.android.core.ui.asString

/** What the sign-in screen asks of the system browser, and what the viewer can do while it is out. */
internal class SystemBrowserActions(
    /** The browser was opened, or -- `false` -- nothing on the device could. */
    val onOpened: (Boolean) -> Unit = {},
    /** The viewer wants the browser again. */
    val onReopen: () -> Unit = {},
    /** The viewer gave up. */
    val onCancel: () -> Unit = {},
)

/**
 * Opens [login] in the system browser, and waits for it to come back.
 *
 * Opened once, not once per composition: turning the phone, or coming back
 * without signing in, must not send the viewer out again. [SystemBrowserLogin.isOpened]
 * is what remembers.
 */
@Composable
internal fun SystemBrowserWaiting(
    login: SystemBrowserLogin,
    error: UiText?,
    actions: SystemBrowserActions,
    onSignInWithCode: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    LaunchedEffect(login) {
        if (!login.isOpened) actions.onOpened(context.openInSystemBrowser(login.url))
    }

    Column(
        modifier =
            modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(BeamSpacing.Large),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
    ) {
        Text(
            text = stringResource(R.string.auth_browser_title),
            style = MaterialTheme.typography.headlineSmall,
            modifier = Modifier.semantics { heading() },
        )
        Text(
            text = stringResource(R.string.auth_browser_instructions),
            style = MaterialTheme.typography.bodyMedium,
        )
        error?.let {
            Text(
                text = it.asString(),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.error,
            )
        }
        Button(onClick = actions.onReopen, modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.auth_browser_reopen))
        }
        OutlinedButton(onClick = onSignInWithCode, modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.auth_sign_in_with_code))
        }
        TextButton(onClick = actions.onCancel, modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.auth_cancel))
        }
    }
}

/**
 * Whether a browser on the device opened [url].
 *
 * The browser is named, because Android would otherwise pick the default one,
 * which may not be the one that supports Custom Tabs.
 */
internal fun Context.openInSystemBrowser(url: String): Boolean {
    val browser = customTabsBrowser() ?: return false
    val customTab = CustomTabsIntent.Builder().build()
    customTab.intent.setPackage(browser)
    return try {
        customTab.launchUrl(this, url.toUri())
        true
    } catch (_: ActivityNotFoundException) {
        false
    }
}
