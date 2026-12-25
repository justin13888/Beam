package dev.beam.android.feature.auth

import dev.beam.android.core.ffi.isAboutClientCertificate
import dev.beam.android.core.ffi.sentence
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.UiText
import dev.beam.android.core.ui.ClientCertificateQuestion
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.CertificateDetails
import uniffi.beam_client_core.DeviceLoginPrompt
import uniffi.beam_client_core.ServerSummary

/** Where the sign-in flow has got to. */
public data class AuthUiState(
    /** Servers already known, offered as shortcuts. */
    val knownServers: List<ServerSummary> = emptyList(),
    /** What the viewer has typed. */
    val address: String = "",
    /** Whether a connection attempt is in flight. */
    val isConnecting: Boolean = false,
    /** Why the last attempt failed, phrased for a person. */
    val error: UiText? = null,
    /**
     * The certificate to ask about, when the server presented one the platform
     * would not accept.
     */
    val pendingTrust: PendingTrust? = null,
    /** The client certificate the server asks this device for, until the viewer has chosen one it accepts. */
    val clientCertificateNeed: ClientCertificateNeed? = null,
    /**
     * The code to show while a device login waits for approval elsewhere.
     * Set instead of [loginUrl] whenever the server offers the device grant.
     */
    val devicePrompt: DeviceLoginPrompt? = null,
    /** The sign-in the system browser is out on. Set instead of [loginUrl] wherever it can be used. */
    val browserLogin: SystemBrowserLogin? = null,
    /** The URL to open in the in-app browser, where the system's cannot be used. */
    val loginUrl: String? = null,
    /**
     * The certificates the viewer accepted for the server being signed in to,
     * so the sign-in browser can reach it when its certificate is one of them.
     */
    val trustedFingerprints: List<String> = emptyList(),
    /** The client certificate chosen for that server, for the sign-in browser to show it. */
    val clientCertificate: String? = null,
    /** The server being signed in to. */
    val serverId: String? = null,
    /** Set once the viewer is signed in. */
    val isSignedIn: Boolean = false,
) {
    /** Whether the address is worth trying at all. */
    public val canConnect: Boolean
        get() = address.isNotBlank() && !isConnecting
}

/** A sign-in in the system browser. */
public data class SystemBrowserLogin(
    /** What to open it with. */
    val url: String,
    /** Whether it has been, so that it is opened once and then only when asked. */
    val isOpened: Boolean = false,
)

/** A server that will not go on without a client certificate it accepts. */
public data class ClientCertificateNeed(
    /** The server that asks. */
    val serverId: String,
    /** What is the matter: none is chosen, or the chosen one will not do, and why. */
    val reason: UiText,
    /** Set while Android's certificate picker is open for it. */
    val question: ClientCertificateQuestion? = null,
)

/** A certificate the viewer is being asked to accept. */
public data class PendingTrust(
    /** The server that presented it. */
    val serverId: String,
    /** The host it was presented for. */
    val host: String,
    /** Everything needed to make the decision an informed one. */
    val details: CertificateDetails,
)

/** This state with [failure] shown for what it is: a question where the viewer can answer it, or an error. */
internal fun AuthUiState.withFailure(failure: BeamException): AuthUiState =
    // An untrusted certificate is a question, not an error: the viewer is
    // the only one who can answer it, and the core has already collected
    // everything they need in order to. So is a client certificate.
    if (failure is BeamException.UntrustedCertificate) {
        copy(
            pendingTrust =
                PendingTrust(
                    serverId = serverId.orEmpty(),
                    host = failure.host,
                    details = failure.details,
                ),
            error = null,
        )
    } else if (failure.isAboutClientCertificate() && serverId != null) {
        copy(
            clientCertificateNeed = ClientCertificateNeed(serverId = serverId, reason = failure.sentence()),
            error = null,
        )
    } else {
        copy(error = failure.toFailure().message)
    }
