package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.R
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.ffi.repository.SessionRepository
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.BrowserSignIn
import uniffi.beam_client_core.DeviceLoginPrompt
import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.SessionState
import uniffi.beam_client_core.UserSummary
import javax.inject.Inject
import javax.inject.Singleton

/**
 * The demo as the one server there is, already signed in to as its
 * administrator, so that the admin screens are open too.
 *
 * Its address is a sentence rather than a URL: nothing connects to it, and it
 * is shown wherever a server's address is. Signing out changes nothing here,
 * because leaving the demo is what it means; adding a server and signing in
 * are the connect screen's, which the demo does not show.
 */
@Singleton
internal class DemoServerRepository
    @Inject
    constructor(
        private val worlds: DemoWorlds,
    ) : ServerRepository {
        override val servers: Flow<List<ServerSummary>> = flow { emit(restore()) }

        override suspend fun restore(): List<ServerSummary> = listOf(activeServer())

        override suspend fun activeServer(): ServerSummary {
            val resources = worlds.world.resources
            return ServerSummary(
                id = DEMO_SERVER_ID,
                displayName = resources.getString(R.string.demo_server_name),
                baseUrl = resources.getString(R.string.demo_server_address),
                state =
                    SessionState.Authenticated(
                        UserSummary(
                            id = DEMO_USER_ID,
                            displayName = resources.getString(R.string.demo_user_name),
                            email = null,
                            isAdmin = true,
                            avatarUrl = null,
                        ),
                    ),
                isActive = true,
            )
        }

        override suspend fun activeServerVersion(): String =
            worlds.world.resources.getString(R.string.demo_server_version)

        override suspend fun selectServer(serverId: String) = Unit

        override suspend fun removeServer(serverId: String) = Unit

        override suspend fun logout(serverId: String) = Unit

        override suspend fun probe(serverId: String) = Unit

        override suspend fun trustCertificate(
            serverId: String,
            fingerprint: String,
        ) = Unit

        override suspend fun forgetCertificates(serverId: String) = Unit

        override suspend fun trustedCertificates(serverId: String): List<String> = emptyList()

        override suspend fun clientCertificate(serverId: String): String? = null

        override suspend fun setClientCertificate(
            serverId: String,
            alias: String?,
        ) = Unit

        override suspend fun addServer(
            baseUrl: String,
            displayName: String?,
        ): ServerSummary = throw noSignIn()

        override suspend fun loginUrl(serverId: String): String = throw noSignIn()

        override suspend fun startBrowserLogin(serverId: String): String? = throw noSignIn()

        override suspend fun completeBrowserLogin(link: String): BrowserSignIn? = null

        override suspend fun startDeviceLogin(serverId: String): DeviceLoginPrompt = throw noSignIn()

        override suspend fun awaitDeviceLogin(
            serverId: String,
            prompt: DeviceLoginPrompt,
        ): UserSummary = throw noSignIn()

        override suspend fun completeLogin(
            serverId: String,
            sessionCookie: String,
        ): UserSummary = throw noSignIn()

        private fun noSignIn() = BeamException.UnknownServer(DEMO_SERVER_ID)
    }

/** The demo account's devices and languages. */
@Singleton
internal class DemoSessionRepository
    @Inject
    constructor(
        private val worlds: DemoWorlds,
    ) : SessionRepository {
        override suspend fun sessions(): List<DeviceSession> = worlds.world.sessions.toList()

        override suspend fun revoke(sessionId: String) {
            worlds.world.sessions.removeAll { it.id == sessionId }
        }

        override suspend fun logoutEverywhere() = Unit

        override suspend fun languagePreferences(): LanguagePreferences = worlds.world.languages

        override suspend fun setLanguagePreferences(preferences: LanguagePreferences): LanguagePreferences =
            preferences.also { worlds.world.languages = it }
    }

internal const val DEMO_USER_ID = DEMO_ID_PREFIX + "user"
