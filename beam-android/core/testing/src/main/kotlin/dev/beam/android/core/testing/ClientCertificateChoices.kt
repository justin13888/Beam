package dev.beam.android.core.testing

import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem
import java.net.URI

/** The client certificate chosen for each server of a [FakeServerRepository], and the one they accept. */
internal class ClientCertificateChoices {
    /** Null while the servers ask for none. */
    var demanded: String? = null

    private val chosen = mutableMapOf<String, String>()

    operator fun get(serverId: String): String? = chosen[serverId]

    operator fun set(
        serverId: String,
        alias: String?,
    ) {
        if (alias == null) chosen -= serverId else chosen[serverId] = alias
    }

    /** What the core throws when [serverId] turns the choice for it down. */
    fun check(serverId: String) {
        val demanded = demanded ?: return
        val host = URI(serverId).host.orEmpty()
        val shown = chosen[serverId] ?: throw BeamException.ClientCertificateRequired(host)
        if (shown != demanded) throw BeamException.ClientCertificateRejected(host, ClientCertificateProblem.Refused)
    }
}
