package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.ServerRepository
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.onStart
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.BrowserSignIn
import uniffi.beam_client_core.DeviceLoginPrompt
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.UserSummary
import javax.inject.Inject
import javax.inject.Singleton

/**
 * The demo while it is on, and the viewer's own servers otherwise.
 *
 * Coming back from the demo, what is known is read again before anything is
 * waited for: the core announces its list only when it changes, and nothing in
 * it changed while the demo was up.
 */
@Singleton
internal class SwitchedServerRepository
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:RealServers private val real: ServerRepository,
        private val demo: DemoServerRepository,
    ) : ServerRepository {
        private val shown: ServerRepository get() = if (mode.isActive.value) demo else real

        @OptIn(ExperimentalCoroutinesApi::class)
        override val servers: Flow<List<ServerSummary>> =
            flow {
                var wasDemo = false
                emitAll(
                    mode.isActive.flatMapLatest { isDemo ->
                        val isReturning = wasDemo && !isDemo
                        wasDemo = isDemo
                        when {
                            isDemo -> demo.servers
                            isReturning -> real.servers.onStart { emit(real.knownServers()) }
                            else -> real.servers
                        }
                    },
                )
            }

        /** What the device remembers; nothing, where that cannot be read, as at start-up. */
        private suspend fun ServerRepository.knownServers(): List<ServerSummary> =
            try {
                restore()
            } catch (_: BeamException) {
                emptyList()
            }

        override suspend fun restore(): List<ServerSummary> = shown.restore()

        override suspend fun addServer(
            baseUrl: String,
            displayName: String?,
        ): ServerSummary = shown.addServer(baseUrl, displayName)

        override suspend fun selectServer(serverId: String) = shown.selectServer(serverId)

        override suspend fun removeServer(serverId: String) = shown.removeServer(serverId)

        override suspend fun loginUrl(serverId: String): String = shown.loginUrl(serverId)

        override suspend fun startBrowserLogin(serverId: String): String? = shown.startBrowserLogin(serverId)

        override suspend fun completeBrowserLogin(link: String): BrowserSignIn? = shown.completeBrowserLogin(link)

        override suspend fun startDeviceLogin(serverId: String): DeviceLoginPrompt = shown.startDeviceLogin(serverId)

        override suspend fun awaitDeviceLogin(
            serverId: String,
            prompt: DeviceLoginPrompt,
        ): UserSummary = shown.awaitDeviceLogin(serverId, prompt)

        override suspend fun completeLogin(
            serverId: String,
            sessionCookie: String,
        ): UserSummary = shown.completeLogin(serverId, sessionCookie)

        override suspend fun logout(serverId: String) = shown.logout(serverId)

        override suspend fun trustCertificate(
            serverId: String,
            fingerprint: String,
        ) = shown.trustCertificate(serverId, fingerprint)

        override suspend fun forgetCertificates(serverId: String) = shown.forgetCertificates(serverId)

        override suspend fun trustedCertificates(serverId: String): List<String> = shown.trustedCertificates(serverId)

        override suspend fun probe(serverId: String) = shown.probe(serverId)

        override suspend fun clientCertificate(serverId: String): String? = shown.clientCertificate(serverId)

        override suspend fun setClientCertificate(
            serverId: String,
            alias: String?,
        ) = shown.setClientCertificate(serverId, alias)

        override suspend fun activeServer(): ServerSummary? = shown.activeServer()

        override suspend fun activeServerVersion(): String = shown.activeServerVersion()
    }
