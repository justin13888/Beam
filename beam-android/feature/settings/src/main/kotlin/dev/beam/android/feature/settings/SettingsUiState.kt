package dev.beam.android.feature.settings

import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.UserPreferences
import dev.beam.android.core.ui.ClientCertificateQuestion
import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.UserSummary

/** Everything the settings screen shows. */
public data class SettingsUiState(
    /** The current preferences. */
    val preferences: UserPreferences = UserPreferences(),
    /** The active server. */
    val server: ServerSummary? = null,
    /** The version of Beam [server] runs; null until it has answered. */
    val serverVersion: String? = null,
    /** Who is signed in. */
    val user: UserSummary? = null,
    /** Other devices signed in as this user. */
    val sessions: List<DeviceSession> = emptyList(),
    /** Certificates accepted for the active server. */
    val trustedCertificates: List<String> = emptyList(),
    /** The name of the client certificate chosen for the active server. */
    val clientCertificate: String? = null,
    /** Set while Android's certificate picker is open for that server. */
    val clientCertificateQuestion: ClientCertificateQuestion? = null,
    /** Set once the viewer has signed out, so the shell can navigate. */
    val isSignedOut: Boolean = false,
    /** Every server this device knows, the active one among them. */
    val servers: List<ServerSummary> = emptyList(),
    /**
     * Set once the viewer has switched to a server they are signed in to, so
     * the shell can start the app afresh against it. A switch to one they are
     * not signed in to sets [isSignedOut] instead: signing in comes first.
     */
    val hasSwitchedServer: Boolean = false,
    /** Why the last action the viewer asked for did not happen, until dismissed. */
    val error: UiText? = null,
    /**
     * The audio and subtitle languages the viewer prefers, as the server
     * stores them; null until they have been read, and the section hidden.
     */
    val languages: LanguagePreferences? = null,
)
