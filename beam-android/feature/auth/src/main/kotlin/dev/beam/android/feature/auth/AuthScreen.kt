package dev.beam.android.feature.auth

import android.webkit.ClientCertRequest
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.BeamInlineProgress
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.ui.ClientCertificatePicker
import dev.beam.android.core.ui.LocalNetworkAccess
import dev.beam.android.core.ui.RemoteTextInput
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.rememberLocalNetworkAccess

/** Sign-in, wired to its view model; [onTryDemo] opens the app on sample data instead. */
@Composable
public fun AuthRoute(
    onSignedIn: () -> Unit,
    onTryDemo: () -> Unit,
    modifier: Modifier = Modifier,
    viewModel: AuthViewModel = hiltViewModel(),
    certificates: SignInCertificates = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val elsewhere by certificates.question.collectAsStateWithLifecycle()

    // Two pickers for two questions: the server's own certificate, which is
    // kept, and one for whoever else the sign-in browser meets, which is not.
    ClientCertificatePicker(state.clientCertificateNeed?.question, viewModel::onClientCertificateChosen)
    ClientCertificatePicker(elsewhere, certificates::onChosen)

    AuthScreen(
        state = state,
        onAddressChange = viewModel::onAddressChange,
        onConnect = { viewModel.connect() },
        onConnectExisting = viewModel::connect,
        onForget = viewModel::forget,
        onAcceptCertificate = viewModel::acceptCertificate,
        onDeclineCertificate = viewModel::declineCertificate,
        onSessionCookie = viewModel::onSessionCookie,
        onSignInCancelled = viewModel::onSignInCancelled,
        onDeviceLoginCancelled = viewModel::onDeviceLoginCancelled,
        onSignInWithCode = viewModel::signInWithCode,
        onSignedIn = onSignedIn,
        modifier = modifier,
        onChooseClientCertificate = viewModel::chooseClientCertificate,
        onDeclineClientCertificate = viewModel::declineClientCertificate,
        onClientCertificateRequest = certificates::answer,
        onBrowserStart = certificates::begin,
        onBrowserEnd = certificates::end,
        onTryDemo = onTryDemo,
        systemBrowser =
            SystemBrowserActions(
                onOpened = viewModel::onSystemBrowserOpened,
                onReopen = viewModel::reopenSystemBrowser,
                onCancel = viewModel::onSignInCancelled,
            ),
    )
}

/** Sign-in, as a function of its state. */
@Composable
internal fun AuthScreen(
    state: AuthUiState,
    onAddressChange: (String) -> Unit,
    onConnect: () -> Unit,
    onConnectExisting: (String) -> Unit,
    onForget: (String) -> Unit,
    onAcceptCertificate: (PendingTrust) -> Unit,
    onDeclineCertificate: () -> Unit,
    onSessionCookie: (String) -> Unit,
    onSignInCancelled: () -> Unit,
    onSignedIn: () -> Unit,
    modifier: Modifier = Modifier,
    onDeviceLoginCancelled: () -> Unit = {},
    onSignInWithCode: () -> Unit = {},
    localNetwork: LocalNetworkAccess = rememberLocalNetworkAccess(),
    onChooseClientCertificate: () -> Unit = {},
    onDeclineClientCertificate: () -> Unit = {},
    onClientCertificateRequest: (ClientCertRequest) -> Unit = ClientCertRequest::ignore,
    onBrowserStart: (url: String, clientCertificate: String?) -> Unit = { _, _ -> },
    onBrowserEnd: () -> Unit = {},
    onTryDemo: () -> Unit = {},
    systemBrowser: SystemBrowserActions = SystemBrowserActions(),
) {
    // Both ways of connecting ask for the local network permission first,
    // where Android has one (#552), and connect whatever the answer.
    val connect = { localNetwork.beforeConnecting(onConnect) }
    val connectExisting = { serverId: String -> localNetwork.beforeConnecting { onConnectExisting(serverId) } }

    // A LaunchedEffect rather than a bare call: navigating from composition
    // fires again on every recomposition, and on configuration change it would
    // navigate a second time onto a destination already on the back stack.
    LaunchedEffect(state.isSignedIn) {
        if (state.isSignedIn) onSignedIn()
    }

    state.pendingTrust?.let { trust ->
        TrustPrompt(
            trust = trust,
            onAccept = { onAcceptCertificate(trust) },
            onDecline = onDeclineCertificate,
        )
    }

    // Not while Android's picker is open: that is another activity in front.
    state.clientCertificateNeed?.takeIf { it.question == null }?.let { need ->
        ClientCertificatePrompt(
            need = need,
            onChoose = onChooseClientCertificate,
            onDecline = onDeclineClientCertificate,
        )
    }

    val devicePrompt = state.devicePrompt
    if (devicePrompt != null) {
        DeviceCode(prompt = devicePrompt, onCancel = onDeviceLoginCancelled, modifier = modifier)
        return
    }

    val browserLogin = state.browserLogin
    if (browserLogin != null) {
        SystemBrowserWaiting(
            login = browserLogin,
            error = state.error,
            actions = systemBrowser,
            onSignInWithCode = onSignInWithCode,
            modifier = modifier,
        )
        return
    }

    val loginUrl = state.loginUrl
    if (loginUrl != null) {
        Column(modifier = modifier.fillMaxSize()) {
            // The second way in, by the device authorization grant.
            TextButton(
                onClick = onSignInWithCode,
                modifier = Modifier.padding(horizontal = BeamSpacing.Small),
            ) { Text(stringResource(R.string.auth_sign_in_with_code)) }
            state.error?.let { error ->
                Text(
                    text = error.asString(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(horizontal = BeamSpacing.Large),
                )
            }
            SignInWebView(
                url = loginUrl,
                trustedFingerprints = state.trustedFingerprints,
                onSessionCookie = onSessionCookie,
                modifier = Modifier.fillMaxWidth().weight(1f),
                clientCertificate = state.clientCertificate,
                onClientCertificateRequest = onClientCertificateRequest,
                onStart = onBrowserStart,
                onEnd = onBrowserEnd,
            )
        }
        return
    }

    // Scrolls, so a short window or a large font can still reach what is
    // below the form.
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .entryFocus(rememberEntryFocus())
                .padding(BeamSpacing.Large),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Medium),
    ) {
        Text(
            text = stringResource(R.string.auth_connect_title),
            style = MaterialTheme.typography.headlineSmall,
            modifier = Modifier.semantics { heading() },
        )
        Text(
            text = stringResource(R.string.auth_connect_description),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        RemoteTextInput { fieldModifier ->
            OutlinedTextField(
                value = state.address,
                onValueChange = onAddressChange,
                label = { Text(stringResource(R.string.auth_server_address)) },
                placeholder = { Text(stringResource(R.string.auth_server_address_placeholder)) },
                singleLine = true,
                isError = state.error != null,
                supportingText = state.error?.let { { Text(it.asString()) } },
                leadingIcon = { Icon(Icons.Rounded.Dns, contentDescription = null) },
                keyboardOptions =
                    KeyboardOptions(
                        // A URI keyboard rather than a text one: it puts `/`, `.` and
                        // `:` on the primary layer, which is most of what an address
                        // is, and suppresses autocorrect -- which otherwise cheerfully
                        // capitalises a hostname into one that does not resolve.
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Go,
                    ),
                keyboardActions = KeyboardActions(onGo = { connect() }),
                modifier = fieldModifier.fillMaxWidth(),
            )
        }

        Button(
            onClick = connect,
            enabled = state.canConnect,
            modifier = Modifier.fillMaxWidth(),
        ) {
            if (state.isConnecting) {
                BeamInlineProgress(modifier = Modifier.padding(end = BeamSpacing.Small))
            }
            Text(stringResource(if (state.isConnecting) R.string.auth_connecting else R.string.auth_connect))
        }

        if (state.knownServers.isNotEmpty()) {
            SectionHeader(title = stringResource(R.string.auth_recent_servers))
            Column(modifier = Modifier.fillMaxWidth()) {
                state.knownServers.forEach { server ->
                    ListItem(
                        headlineContent = { Text(server.displayName) },
                        supportingContent = { Text(server.baseUrl) },
                        trailingContent = {
                            IconButton(onClick = { onForget(server.id) }) {
                                Icon(
                                    Icons.Rounded.Close,
                                    contentDescription =
                                        stringResource(
                                            R.string.auth_forget_server_description,
                                            server.displayName,
                                        ),
                                )
                            }
                        },
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .clickable { connectExisting(server.id) },
                    )
                }
            }
        }

        // After the servers this device knows: they are what someone who has
        // any came for. With none, it follows Connect.
        TryDemo(onTryDemo = onTryDemo, enabled = !state.isConnecting)
    }
}

/** The way in for someone with no server: what the demo is, under the button that opens it. */
@Composable
private fun TryDemo(
    onTryDemo: () -> Unit,
    enabled: Boolean,
) {
    Column(verticalArrangement = Arrangement.spacedBy(BeamSpacing.Tiny)) {
        OutlinedButton(
            onClick = onTryDemo,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
        ) { Text(stringResource(R.string.auth_try_demo)) }
        Text(
            text = stringResource(R.string.auth_try_demo_description),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
