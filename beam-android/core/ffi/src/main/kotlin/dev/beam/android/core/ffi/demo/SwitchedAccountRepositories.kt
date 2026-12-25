package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.SessionRepository
import dev.beam.android.core.model.UserPreferences
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.update
import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences
import javax.inject.Inject
import javax.inject.Singleton

/** The demo account while the demo is on, and the viewer's own otherwise. */
@Singleton
internal class SwitchedSessionRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: SessionRepository,
        private val demo: DemoSessionRepository,
    ) : SessionRepository {
        private val shown: SessionRepository get() = if (mode.isActive.value) demo else real

        override suspend fun sessions(): List<DeviceSession> = shown.sessions()

        override suspend fun revoke(sessionId: String) = shown.revoke(sessionId)

        override suspend fun logoutEverywhere() = shown.logoutEverywhere()

        override suspend fun languagePreferences(): LanguagePreferences = shown.languagePreferences()

        override suspend fun setLanguagePreferences(preferences: LanguagePreferences): LanguagePreferences =
            shown.setLanguagePreferences(preferences)
    }

/**
 * The device's settings, which the demo starts from and changes only a copy of:
 * what the viewer tries there is gone when they leave.
 */
@Singleton
internal class SwitchedPreferencesRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: PreferencesRepository,
        private val worlds: DemoWorlds,
    ) : PreferencesRepository {
        @OptIn(ExperimentalCoroutinesApi::class)
        override val preferences: Flow<UserPreferences> =
            mode.isActive.flatMapLatest { isDemo ->
                if (isDemo) {
                    combine(real.preferences, worlds.world.preferences) { stored, changed -> changed ?: stored }
                } else {
                    real.preferences
                }
            }

        override suspend fun update(transform: (UserPreferences) -> UserPreferences) {
            if (!mode.isActive.value) return real.update(transform)
            val changed = worlds.world.preferences
            val stored = real.preferences.first()
            changed.update { transform(it ?: stored) }
        }

        // About what this device stores, which the demo does not touch.
        override val storageWasReset: Flow<Boolean> = real.storageWasReset

        override suspend fun acknowledgeStorageReset() = real.acknowledgeStorageReset()
    }
