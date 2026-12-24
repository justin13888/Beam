package dev.beam.android.core.testing

import uniffi.beam_client_core.ServerSummary
import java.net.URI

/** `beam.local`, `https://beam.local/` and `HTTPS://Beam.Local` are one origin, defaulting to HTTPS. */
internal fun originOf(address: String): URI {
    val trimmed = address.trim()
    val parsed = URI(if ("://" in trimmed) trimmed else "https://$trimmed")
    val scheme = parsed.scheme.lowercase()
    val defaultPort = if (scheme == "http") 80 else 443
    val port = parsed.port.takeUnless { it == defaultPort } ?: -1
    return URI(scheme, null, parsed.host.lowercase(), port, null, null, null)
}

/** The core's `server_id_for`: the origin itself, so no two servers share an id. */
internal fun idFor(origin: URI): String = origin.toString()

/** The core lists servers by display name. */
internal fun sorted(servers: List<ServerSummary>): List<ServerSummary> = servers.sortedBy { it.displayName }
