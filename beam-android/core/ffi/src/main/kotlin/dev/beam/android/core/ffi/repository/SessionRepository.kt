package dev.beam.android.core.ffi.repository

import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences

/** The signed-in account: its devices, and its language preferences. */
public interface SessionRepository {
    /** Every device signed in as this user. */
    public suspend fun sessions(): List<DeviceSession>

    /** Revoke one device. */
    public suspend fun revoke(sessionId: String)

    /** End every session everywhere, including this one. */
    public suspend fun logoutEverywhere()

    /**
     * The audio and subtitle languages this user prefers, which the server
     * reads to name the tracks playback starts on.
     */
    public suspend fun languagePreferences(): LanguagePreferences

    /** Replace them, answering them as the server stored them. */
    public suspend fun setLanguagePreferences(preferences: LanguagePreferences): LanguagePreferences
}
