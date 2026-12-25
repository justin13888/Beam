package dev.beam.android

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.DeviceProfiles
import dev.beam.android.core.ffi.demo.DemoMode
import dev.beam.android.core.ffi.demo.RealServers
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.media.download.DownloadRepository
import dev.beam.android.core.model.UserPreferences
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.dropWhile
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.SessionState
import javax.inject.Inject

/** What the shell needs before it can render anything. */
public data class MainUiState(
    /** Whether the stored session has been read yet. */
    val isReady: Boolean = false,
    /**
     * Whether there is a usable session.
     *
     * A stored session counts from the moment it is restored -- the core
     * restores it signed in without asking the server -- and stops counting
     * when the server refuses it. The demo is not a session: this says what is
     * on this device whether or not the demo is shown.
     */
    val isSignedIn: Boolean = false,
    /**
     * Whether the server has refused the active server's session, which is
     * the shell's cue to send the viewer back to sign-in wherever they are.
     */
    val isSessionExpired: Boolean = false,
    /** Whether the signed-in user administers this server. */
    val isAdmin: Boolean = false,
    /** Whether damaged storage was cleared and the viewer is still to be told. */
    val storageWasReset: Boolean = false,
    /** The current preferences, which the theme reads. */
    val preferences: UserPreferences = UserPreferences(),
)

/** Restores the session and tells the core what this device can decode. */
@HiltViewModel
public class MainViewModel
    @Inject
    constructor(
        @param:RealServers private val servers: ServerRepository,
        private val playback: PlaybackRepository,
        private val preferences: PreferencesRepository,
        private val downloads: DownloadRepository,
        @dagger.hilt.android.qualifiers.ApplicationContext private val context: android.content.Context,
        private val demo: DemoMode,
        private val savedState: SavedStateHandle,
    ) : ViewModel() {
        private val mutableState = MutableStateFlow(MainUiState())
        public val state: StateFlow<MainUiState> = mutableState.asStateFlow()

        /** Whether the demo is shown instead of the viewer's own servers. */
        public val isDemo: StateFlow<Boolean> = demo.isActive

        init {
            // The system restores the screens the viewer was on after it has
            // ended the process, so the demo they were in is opened again,
            // afresh, before any of them asks for anything.
            if (savedState.get<Boolean>(DEMO_KEY) == true) demo.enter()
            // The demo outlives an activity that finished with it on. One
            // started since then shows it too, so it has to be saved here as
            // well, or its screens would be restored over the viewer's servers.
            if (demo.isActive.value) savedState[DEMO_KEY] = true
            viewModelScope.launch {
                preferences.preferences.collect { value ->
                    mutableState.update { it.copy(preferences = value) }
                }
            }
            viewModelScope.launch {
                preferences.storageWasReset.collect { value ->
                    mutableState.update { it.copy(storageWasReset = value) }
                }
            }
            viewModelScope.launch {
                val softwareDecode = preferences.preferences.map { it.allowSoftwareDecode }.distinctUntilChanged()
                val allowSoftware = softwareDecode.first()
                // The capability profile is sent before anything is browsed, so the
                // first "play" the viewer taps already knows what this device can
                // decode. Sending it lazily would mean the first selection ran
                // against an empty profile and rejected every file.
                sendDeviceProfile(allowSoftware)
                // And again whenever the software-decode toggle changes, so the
                // next selection is made against what the viewer now allows. The
                // value just sent is skipped, not sent twice.
                launch {
                    softwareDecode
                        .dropWhile { it == allowSoftware }
                        .collect { sendDeviceProfile(it) }
                }

                val active =
                    runCatching { servers.restore() }
                        .getOrDefault(emptyList())
                        .firstOrNull { it.isActive }
                val session = active?.state

                mutableState.update {
                    it.copy(
                        isReady = true,
                        isSignedIn = session is SessionState.Authenticated,
                        isSessionExpired = session is SessionState.Expired,
                        isAdmin = (session as? SessionState.Authenticated)?.user?.isAdmin ?: false,
                    )
                }
            }
            viewModelScope.launch {
                // Who administers what is per server: switching servers in
                // settings, or signing in to another, changes it. So does a
                // session the server refuses mid-use.
                servers.servers.collect { known ->
                    val session = known.firstOrNull { it.isActive }?.state
                    mutableState.update {
                        it.copy(
                            // Before the restore has answered, the list is not
                            // yet the one this device restored.
                            isSignedIn = if (it.isReady) session is SessionState.Authenticated else it.isSignedIn,
                            isSessionExpired = session is SessionState.Expired,
                            isAdmin = (session as? SessionState.Authenticated)?.user?.isAdmin ?: false,
                        )
                    }
                }
            }
        }

        /** Show the demo (#615). Nothing the viewer has on this device changes. */
        public fun enterDemo() {
            savedState[DEMO_KEY] = true
            demo.enter()
        }

        /** Go back to the viewer's own servers, forgetting what was done in the demo. */
        public fun leaveDemo() {
            savedState[DEMO_KEY] = false
            demo.leave()
        }

        /**
         * The viewer has read that this device's storage was reset.
         *
         * The download records went with it, so what is left of the downloads
         * is bytes that nothing lists and nothing could delete later. They go
         * first: a process that dies in between tells the viewer again rather
         * than leaving them.
         */
        public fun acknowledgeStorageReset() {
            viewModelScope.launch {
                try {
                    downloads.removeAll()
                } catch (_: BeamException) {
                    // Files left behind are no reason to keep the notice up.
                }
                preferences.acknowledgeStorageReset()
            }
        }

        /**
         * Tell the core what this device can decode. A failure is not the
         * viewer's to see: the core keeps the profile it had, and the next
         * selection is no worse than it was.
         */
        private suspend fun sendDeviceProfile(allowSoftware: Boolean) {
            runCatching { playback.setDeviceProfile(DeviceProfiles.build(context, allowSoftware)) }
        }

        private companion object {
            const val DEMO_KEY = "demo"
        }
    }
