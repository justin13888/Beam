package dev.beam.android.feature.auth

import dev.beam.android.core.ffi.repository.ServerRepository

/**
 * The change that opens a browser on signing in to [serverId]: the system's
 * where it can be used (ADR-0024), otherwise the in-app one.
 *
 * Not the system's for a server the viewer trusted by its certificate's
 * fingerprint. Only this app knows of that, so the browser would refuse the
 * server, or have the viewer override a warning on every visit.
 */
internal suspend fun BrowserAvailability.openOn(
    serverId: String,
    servers: ServerRepository,
): (AuthUiState) -> AuthUiState {
    val url =
        if (hasSystemBrowser() && servers.trustedCertificates(serverId).isEmpty()) {
            servers.startBrowserLogin(serverId)
        } else {
            null
        }
    if (url == null) return inAppBrowserOn(serverId, servers)
    return { it.copy(isConnecting = false, browserLogin = SystemBrowserLogin(url)) }
}

/**
 * The change that opens the in-app browser on [serverId], with the certificates
 * the viewer accepted for it. Read here rather than once per server, because
 * accepting a certificate begins sign-in again, and the browser must see the
 * pin it just recorded.
 */
internal suspend fun inAppBrowserOn(
    serverId: String,
    servers: ServerRepository,
): (AuthUiState) -> AuthUiState {
    val url = servers.loginUrl(serverId)
    val fingerprints = servers.trustedCertificates(serverId)
    val clientCertificate = servers.clientCertificate(serverId)
    return {
        it.copy(
            isConnecting = false,
            browserLogin = null,
            loginUrl = url,
            trustedFingerprints = fingerprints,
            clientCertificate = clientCertificate,
        )
    }
}
