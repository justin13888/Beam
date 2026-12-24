package dev.beam.android.feature.settings

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.component.SectionHeader

/**
 * The certificate this device shows the active server, by the name Android
 * gives it. Always there for a server reached over TLS, chosen or not: this is
 * where a message about a client certificate sends the viewer.
 */
internal fun LazyListScope.clientCertificateItems(
    chosen: String?,
    onChoose: () -> Unit,
    onForget: () -> Unit,
) {
    item(key = "client-certificate-header") {
        SectionHeader(title = stringResource(R.string.settings_client_certificate))
    }
    item(key = "client-certificate") {
        ListItem(
            headlineContent = { Text(chosen ?: stringResource(R.string.settings_client_certificate_none)) },
            supportingContent = { Text(stringResource(R.string.settings_client_certificate_description)) },
            modifier = Modifier.fillMaxWidth().clickable(onClick = onChoose),
        )
    }
    if (chosen != null) {
        item(key = "forget-client-certificate") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_forget_client_certificate)) },
                supportingContent = { Text(stringResource(R.string.settings_forget_client_certificate_description)) },
                modifier = Modifier.fillMaxWidth().clickable(onClick = onForget),
            )
        }
    }
}
