package dev.beam.android.feature.auth

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.media.download.DownloadRepository
import dev.beam.android.core.model.uiText
import dev.beam.android.core.ui.ClientCertificateQuestion
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.DeviceLoginPrompt
import javax.inject.Inject

/**
 * Adding a server, deciding whether to trust it, and signing in.
 *
 * Where there is a usable browser -- a phone -- sign-in opens the in-app
 * browser, lifting the session cookie out of it since the provider
 * cannot redirect back to a custom scheme, and [signInWithCode] offers the
 * device authorization grant (ADR-0017) as a second choice. Where there is
 * none -- a TV -- the device grant comes first: the screen shows a code, the
 * viewer approves it in any browser, and polling hands back the session; the
 * in-app browser is the fallback when the server answers 501 because its
 * identity provider does not offer the grant.
 */
@HiltViewModel
public class AuthViewModel
    @Inject
    constructor(
        private val servers: ServerRepository,
        private val browser: BrowserAvailability,
        private val downloads: DownloadRepository,
    ) : ViewModel() {
        private val mutableState = MutableStateFlow(AuthUiState())

        /** The poll loop of the device login in progress, if any. */
        private var devicePolling: Job? = null
        public val state: StateFlow<AuthUiState> = mutableState.asStateFlow()

        init {
            viewModelScope.launch {
                val known = runCatching { servers.restore() }.getOrDefault(emptyList())
                mutableState.update { it.copy(knownServers = known) }
            }
        }

        /** The viewer typed an address. */
        public fun onAddressChange(value: String) {
            mutableState.update { it.copy(address = value, error = null) }
        }

        /** Try the typed address, or an already-known server. */
        public fun connect(existingServerId: String? = null) {
            val current = mutableState.value
            if (existingServerId == null && !current.canConnect) return

            mutableState.update {
                it.copy(isConnecting = true, error = null, pendingTrust = null, clientCertificateNeed = null)
            }
            viewModelScope.launch {
                try {
                    val serverId =
                        existingServerId ?: servers
                            .addServer(current.address.trim(), displayName = null)
                            .id
                    servers.selectServer(serverId)
                    beginSignIn(serverId)
                } catch (failure: BeamException) {
                    fail(failure) { it.copy(isConnecting = false) }
                }
            }
        }

        /**
         * The viewer accepted a certificate. Retry the connection that failed.
         *
         * Retried automatically rather than making them press connect again: they
         * have already expressed the intent twice, and asking a third time is just
         * friction.
         */
        public fun acceptCertificate(trust: PendingTrust) {
            mutableState.update { it.copy(pendingTrust = null, isConnecting = true) }
            viewModelScope.launch {
                try {
                    servers.trustCertificate(trust.serverId, trust.details.sha256Fingerprint)
                    beginSignIn(trust.serverId)
                } catch (failure: BeamException) {
                    fail(failure) { it.copy(isConnecting = false) }
                }
            }
        }

        /** Open Android's certificate picker, for the viewer to choose another. */
        public fun chooseClientCertificate() {
            val need = mutableState.value.clientCertificateNeed ?: return
            viewModelScope.launch { ask(need) }
        }

        /**
         * The viewer chose the client certificate [alias] for the server that
         * asked, or none. With one, the connection that failed is retried, as
         * it is after [acceptCertificate].
         */
        public fun onClientCertificateChosen(alias: String?) {
            val need = mutableState.value.clientCertificateNeed ?: return
            if (alias == null) {
                mutableState.update { it.copy(clientCertificateNeed = need.copy(question = null)) }
                return
            }
            mutableState.update { it.copy(clientCertificateNeed = null, isConnecting = true, error = null) }
            viewModelScope.launch {
                try {
                    servers.setClientCertificate(need.serverId, alias)
                    beginSignIn(need.serverId)
                } catch (failure: BeamException) {
                    fail(failure) { it.copy(isConnecting = false) }
                }
            }
        }

        /** The viewer will not choose a client certificate. */
        public fun declineClientCertificate() {
            mutableState.update { it.copy(clientCertificateNeed = null, error = it.clientCertificateNeed?.reason) }
        }

        private suspend fun ask(need: ClientCertificateNeed) {
            val current = runCatching { servers.clientCertificate(need.serverId) }.getOrNull()
            val question = ClientCertificateQuestion.forServer(need.serverId, current)
            mutableState.update { it.copy(clientCertificateNeed = need.copy(question = question)) }
        }

        /**
         * Once the server answers at all, the in-app browser where there is
         * one. Otherwise device login first, and the in-app browser when the
         * server says it has no device grant. Any other failure is the
         * caller's to report.
         *
         * The server is asked first because the browser cannot ask the viewer
         * to trust a certificate or to choose one: it would show a blank page.
         */
        private suspend fun beginSignIn(serverId: String) {
            mutableState.update { it.copy(serverId = serverId) }
            servers.probe(serverId)
            if (browser.hasUsableBrowser()) {
                openBrowser(serverId)
                return
            }
            val prompt =
                try {
                    servers.startDeviceLogin(serverId)
                } catch (unsupported: BeamException.Server) {
                    if (unsupported.status.toInt() != NOT_IMPLEMENTED) throw unsupported
                    openBrowser(serverId)
                    return
                }
            mutableState.update { it.copy(isConnecting = false, devicePrompt = prompt) }
            startPolling(serverId, prompt)
        }

        /**
         * Open the sign-in browser on [serverId], with the certificates the
         * viewer accepted for it. Read here rather than once per server,
         * because accepting a certificate begins sign-in again, and the
         * browser must see the pin it just recorded.
         */
        private suspend fun openBrowser(serverId: String) {
            val url = servers.loginUrl(serverId)
            val fingerprints = servers.trustedCertificates(serverId)
            val clientCertificate = servers.clientCertificate(serverId)
            mutableState.update {
                it.copy(
                    isConnecting = false,
                    loginUrl = url,
                    trustedFingerprints = fingerprints,
                    clientCertificate = clientCertificate,
                )
            }
        }

        /**
         * The viewer chose to sign in with a code rather than in the in-app
         * browser. The browser stays open until the server has issued one, so
         * a server without the device grant leaves the viewer where they were.
         */
        public fun signInWithCode() {
            val serverId = mutableState.value.serverId ?: return
            mutableState.update { it.copy(error = null) }
            viewModelScope.launch {
                val prompt =
                    try {
                        servers.startDeviceLogin(serverId)
                    } catch (failure: BeamException) {
                        fail(failure) { it }
                        return@launch
                    }
                mutableState.update { it.copy(loginUrl = null, devicePrompt = prompt) }
                startPolling(serverId, prompt)
            }
        }

        private fun startPolling(
            serverId: String,
            prompt: DeviceLoginPrompt,
        ) {
            devicePolling?.cancel()
            devicePolling =
                viewModelScope.launch {
                    awaitDeviceLogin(serverId, prompt)
                }
        }

        /**
         * Wait until the viewer approves, refuses, or the code expires.
         *
         * The polling -- its interval, `slow_down`, `Retry-After`, polling
         * through a failure a later poll could get past -- is the core's,
         * written once for every client. Only what ends the flow reaches
         * here: a sign-in, or a failure shown to the viewer.
         */
        private suspend fun awaitDeviceLogin(
            serverId: String,
            prompt: DeviceLoginPrompt,
        ) {
            try {
                servers.awaitDeviceLogin(serverId, prompt)
                mutableState.update { it.copy(devicePrompt = null, isSignedIn = true) }
            } catch (failure: BeamException) {
                fail(failure) { it.copy(devicePrompt = null) }
            }
        }

        /** The viewer gave up waiting for the device login. */
        public fun onDeviceLoginCancelled() {
            devicePolling?.cancel()
            devicePolling = null
            mutableState.update { it.copy(devicePrompt = null) }
        }

        /** The viewer declined a certificate. */
        public fun declineCertificate() {
            mutableState.update {
                it.copy(
                    pendingTrust = null,
                    error = uiText(R.string.auth_certificate_not_accepted),
                )
            }
        }

        /** The browser produced a session cookie. */
        public fun onSessionCookie(cookie: String) {
            val serverId = mutableState.value.serverId ?: return
            viewModelScope.launch {
                try {
                    servers.completeLogin(serverId, cookie)
                    mutableState.update { it.copy(isSignedIn = true, loginUrl = null) }
                } catch (failure: BeamException) {
                    fail(failure) { it.copy(loginUrl = null) }
                }
            }
        }

        /** The viewer closed the sign-in browser without finishing. */
        public fun onSignInCancelled() {
            mutableState.update { it.copy(loginUrl = null) }
        }

        /**
         * Forget a server offered as a shortcut, with the downloads fetched
         * from it.
         *
         * The downloads go whatever the core answers: it unlists the server
         * before any write that can fail, so a removal that reports failure
         * has already forgotten it, and keeping the downloads would orphan
         * them under a server nothing lists.
         */
        public fun forget(serverId: String) {
            viewModelScope.launch {
                runCatching { servers.removeServer(serverId) }
                runCatching { downloads.removeServer(serverId) }
                val known = runCatching { servers.restore() }.getOrDefault(emptyList())
                mutableState.update { it.copy(knownServers = known) }
            }
        }

        /** Leave the step [settle] ends, and show [failure] for what it is. */
        private suspend fun fail(
            failure: BeamException,
            settle: (AuthUiState) -> AuthUiState,
        ) {
            mutableState.update { settle(it).withFailure(failure) }
            // The first time a server asks there is nothing to explain that
            // the picker does not, so it opens at once.
            if (failure is BeamException.ClientCertificateRequired) {
                mutableState.value.clientCertificateNeed?.let { ask(it) }
            }
        }

        private companion object {
            /** The status a server without the device grant answers. */
            const val NOT_IMPLEMENTED = 501
        }
    }
