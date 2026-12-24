package dev.beam.android.feature.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.isAboutClientCertificate
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.ffi.repository.SessionRepository
import dev.beam.android.core.ffi.sentence
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.download.DownloadRepository
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.QualityPreference
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.UserPreferences
import dev.beam.android.core.model.uiText
import dev.beam.android.core.ui.ClientCertificateQuestion
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.SessionState
import uniffi.beam_client_core.UserSummary
import javax.inject.Inject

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

/** Preferences, the account, and this device's trust decisions. */
@HiltViewModel
public class SettingsViewModel
    @Inject
    constructor(
        private val preferences: PreferencesRepository,
        private val servers: ServerRepository,
        private val sessions: SessionRepository,
        private val downloads: DownloadRepository,
    ) : ViewModel() {
        private val mutableState = MutableStateFlow(SettingsUiState())
        public val state: StateFlow<SettingsUiState> = mutableState.asStateFlow()

        init {
            viewModelScope.launch {
                preferences.preferences.collect { value ->
                    mutableState.update { it.copy(preferences = value) }
                }
            }
            viewModelScope.launch {
                servers.servers.collect { known ->
                    mutableState.update { it.copy(servers = known) }
                }
            }
            refresh()
        }

        /**
         * Make another known server the active one.
         *
         * Everything on screen belongs to the server it was loaded from, so a
         * switch is a fresh start: home, against the new server, when the
         * viewer is signed in there; sign-in first when they are not.
         */
        public fun switchServer(serverId: String) {
            if (mutableState.value.server?.id == serverId) return
            viewModelScope.launch {
                runCatching { servers.selectServer(serverId) }.onFailure { return@launch }
                val chosen = runCatching { servers.activeServer() }.getOrNull()
                if (chosen?.state is SessionState.Authenticated) {
                    mutableState.update { it.copy(hasSwitchedServer = true) }
                } else {
                    mutableState.update { it.copy(isSignedOut = true) }
                }
            }
        }

        /**
         * Forget a server this device is not using, with its session, its
         * queued progress and the downloads fetched from it. The active one is
         * signed out of instead, which is the account row's button.
         *
         * The downloads go whatever the core answers: it unlists the server
         * before any write that can fail, so a removal that reports failure
         * has already forgotten it, and keeping the downloads would orphan
         * them under a server nothing lists.
         */
        public fun removeServer(serverId: String) {
            if (mutableState.value.server?.id == serverId) return
            viewModelScope.launch {
                runCatching { servers.removeServer(serverId) }
                runCatching { downloads.removeServer(serverId) }
            }
        }

        /** Reload the account and server sections. */
        public fun refresh() {
            // On its own, so a server slow to answer holds up nothing else.
            viewModelScope.launch {
                val version = runCatching { servers.activeServerVersion() }.getOrNull()
                mutableState.update { it.copy(serverVersion = version) }
            }
            viewModelScope.launch {
                val server = runCatching { servers.activeServer() }.getOrNull()
                val user = (server?.state as? SessionState.Authenticated)?.user
                val devices = runCatching { sessions.sessions() }.getOrDefault(emptyList())
                val certificates =
                    server
                        ?.let { runCatching { servers.trustedCertificates(it.id) }.getOrNull() }
                        .orEmpty()
                val clientCertificate =
                    server?.let { runCatching { servers.clientCertificate(it.id) }.getOrNull() }
                val languages = user?.let { runCatching { sessions.languagePreferences() }.getOrNull() }

                mutableState.update {
                    it.copy(
                        server = server,
                        user = user,
                        sessions = devices,
                        trustedCertificates = certificates,
                        clientCertificate = clientCertificate,
                        languages = languages,
                    )
                }
            }
        }

        /** Change the colour scheme. */
        public fun setThemeMode(mode: ThemeMode): Unit = edit { it.copy(themeMode = mode) }

        /** Change where the palette comes from. */
        public fun setPaletteSource(source: PaletteSource): Unit = edit { it.copy(paletteSource = source) }

        /** Change which source the player reaches for first. */
        public fun setQuality(quality: QualityPreference): Unit = edit { it.copy(quality = quality) }

        /** Turn auto-advance on or off. */
        public fun setAutoPlayNext(enabled: Boolean): Unit = edit { it.copy(autoPlayNext = enabled) }

        /** Allow or forbid software decoding. */
        public fun setAllowSoftwareDecode(enabled: Boolean): Unit = edit { it.copy(allowSoftwareDecode = enabled) }

        /** Allow or forbid downloads without Wi-Fi. */
        public fun setDownloadOverCellular(enabled: Boolean): Unit = edit { it.copy(downloadOverCellular = enabled) }

        /**
         * Store the viewer's language preferences on the server, which names
         * the tracks every later playback starts on from them. The section
         * then shows what the server stored -- `ja` as `jpn` -- and a refusal
         * is said, leaving the stored preferences as they were.
         */
        public fun setLanguagePreferences(preferences: LanguagePreferences) {
            viewModelScope.launch {
                try {
                    val stored = sessions.setLanguagePreferences(preferences)
                    mutableState.update { it.copy(languages = stored) }
                } catch (failure: BeamException) {
                    mutableState.update {
                        it.copy(error = uiText(R.string.settings_save_languages_failed, failure.toFailure().message))
                    }
                }
            }
        }

        /** Revoke one signed-in device. */
        public fun revokeSession(sessionId: String) {
            viewModelScope.launch {
                runCatching { sessions.revoke(sessionId) }
                refresh()
            }
        }

        /**
         * Withdraw trust from every certificate accepted for the active server.
         *
         * Offered because a trust decision made once, possibly hastily, should be
         * reversible without reinstalling the app.
         */
        public fun forgetCertificates() {
            val serverId = mutableState.value.server?.id ?: return
            viewModelScope.launch {
                runCatching { servers.forgetCertificates(serverId) }
                refresh()
            }
        }

        /** Open Android's certificate picker for the active server. */
        public fun chooseClientCertificate() {
            mutableState.update { state ->
                val server = state.server ?: return
                state.copy(
                    clientCertificateQuestion =
                        ClientCertificateQuestion.forServer(server.baseUrl, state.clientCertificate),
                )
            }
        }

        /** The viewer chose the client certificate [alias], or closed the picker without one. */
        public fun onClientCertificateChosen(alias: String?) {
            mutableState.update { it.copy(clientCertificateQuestion = null) }
            if (alias != null) setClientCertificate(alias)
        }

        /** Stop showing the active server a client certificate. */
        public fun forgetClientCertificate(): Unit = setClientCertificate(null)

        /**
         * Keep the choice, then ask the server whether it will do, so that the
         * wrong one is said here rather than on the next screen. A choice that
         * could not be kept is always said: the core may use it until the app
         * is restarted, and then it is gone. Any other trouble reaching the
         * server is not about the choice and not said.
         */
        private fun setClientCertificate(alias: String?) {
            val serverId = mutableState.value.server?.id ?: return
            viewModelScope.launch {
                val trouble =
                    failureOf { servers.setClientCertificate(serverId, alias) }
                        ?: alias?.let {
                            failureOf { servers.probe(serverId) }?.takeIf { it.isAboutClientCertificate() }
                        }
                if (trouble != null) mutableState.update { it.copy(error = trouble.sentence()) }
                refresh()
            }
        }

        private inline fun failureOf(call: () -> Unit): BeamException? =
            try {
                call()
                null
            } catch (failure: BeamException) {
                failure
            }

        /** Sign out of this device. */
        public fun signOut() {
            val serverId = mutableState.value.server?.id ?: return
            viewModelScope.launch {
                runCatching { servers.logout(serverId) }
                mutableState.update { it.copy(isSignedOut = true) }
            }
        }

        /**
         * End every session everywhere, including this one.
         *
         * A failure is reported, not taken as done: the viewer asked for the
         * other devices to be signed out, and leaving the screen as though
         * they were would be a security-relevant lie. This device stays signed
         * in so they can try again.
         */
        public fun signOutEverywhere() {
            mutableState.update { it.copy(error = null) }
            viewModelScope.launch {
                try {
                    sessions.logoutEverywhere()
                    mutableState.update { it.copy(isSignedOut = true) }
                } catch (failure: BeamException) {
                    mutableState.update {
                        it.copy(
                            error = uiText(R.string.settings_sign_out_everywhere_failed, failure.toFailure().message),
                        )
                    }
                }
            }
        }

        /** Dismiss the last error. */
        public fun clearError() {
            mutableState.update { it.copy(error = null) }
        }

        private fun edit(transform: (UserPreferences) -> UserPreferences) {
            viewModelScope.launch { preferences.update(transform) }
        }
    }
