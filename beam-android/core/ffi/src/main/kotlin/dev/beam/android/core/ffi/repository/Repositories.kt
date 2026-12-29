package dev.beam.android.core.ffi.repository

import kotlinx.coroutines.flow.Flow
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.BrowserSignIn
import uniffi.beam_client_core.CollectionDetail
import uniffi.beam_client_core.CollectionPage
import uniffi.beam_client_core.DeviceLoginPrompt
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaLanguages
import uniffi.beam_client_core.MediaPage
import uniffi.beam_client_core.PersonDetail
import uniffi.beam_client_core.PersonPage
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.UserSummary

// Every screen depends on one of these interfaces rather than on `BeamClient`
// directly. That is what lets a feature's tests swap the server for a fake and
// run on the JVM without an emulator. What the core decides locally -- cursor
// paging, retryability, the part timeline -- is called directly instead, and
// those tests run it against the host build of the core that
// `beam.android.nativecore` puts on the JNA library path.

/** Which servers are known, and who we are on them. */
public interface ServerRepository {
    /** The known servers, re-emitted whenever one is added, chosen or removed. */
    public val servers: Flow<List<ServerSummary>>

    /**
     * The known servers, with their stored sessions, read from this device the
     * first time and from memory after that.
     *
     * Every way into the app waits for this before it asks anything of a
     * server, because the system starts the process for the download service,
     * the widget or the media session as readily as for a screen, and until
     * the registry has been read there is no server and no session. Safe to
     * call from all of them at once: one reads and the rest wait for it. A
     * read that failed is tried again by the next caller.
     */
    public suspend fun restore(): List<ServerSummary>

    /** Add a server by address, and make it the active one. */
    public suspend fun addServer(
        baseUrl: String,
        displayName: String?,
    ): ServerSummary

    /** Make an already-known server the active one. */
    public suspend fun selectServer(serverId: String)

    /** Forget a server, its session, and its queued progress. */
    public suspend fun removeServer(serverId: String)

    /** The URL to open in the in-app browser to sign in. */
    public suspend fun loginUrl(serverId: String): String

    /** The URL to open in the system browser to sign in; null when the server is too old for it. */
    public suspend fun startBrowserLogin(serverId: String): String?

    /**
     * Finish the sign-in the system browser opened the app with [link] for.
     * Null when there is none to finish.
     */
    public suspend fun completeBrowserLogin(link: String): BrowserSignIn?

    /**
     * Begin signing in without a browser, by the device authorization grant.
     *
     * Throws a non-retryable 501 when the server's identity provider does not
     * offer the grant, which is the cue to fall back to [loginUrl].
     */
    public suspend fun startDeviceLogin(serverId: String): DeviceLoginPrompt

    /**
     * Poll the device login [prompt] began until it signs in, at the pace RFC
     * 8628 sets; the core owns the loop. Throws whatever ends the flow -- a
     * refusal, an expiry, an unknown flow. Cancelling the coroutine stops it.
     */
    public suspend fun awaitDeviceLogin(
        serverId: String,
        prompt: DeviceLoginPrompt,
    ): UserSummary

    /** Hand over a cookie lifted from the browser, and verify it. */
    public suspend fun completeLogin(
        serverId: String,
        sessionCookie: String,
    ): UserSummary

    /** End the session on this device. */
    public suspend fun logout(serverId: String)

    /**
     * Accept a certificate the verifier turned away.
     *
     * Only ever called after the viewer has been shown the certificate and has
     * agreed to it.
     */
    public suspend fun trustCertificate(
        serverId: String,
        fingerprint: String,
    )

    /** Withdraw trust from every certificate accepted for a server. */
    public suspend fun forgetCertificates(serverId: String)

    /** The certificates the viewer has accepted for a server. */
    public suspend fun trustedCertificates(serverId: String): List<String>

    /**
     * Whether the server can be reached: returns when it answers, and throws
     * what stands in the way when it does not -- an untrusted certificate or
     * a client certificate it asks for among them.
     */
    public suspend fun probe(serverId: String)

    /** The device certificate shown to a server that asks who is connecting, by its alias; null when none is chosen. */
    public suspend fun clientCertificate(serverId: String): String?

    /**
     * Show the device certificate [alias] to the server from now on, or none.
     *
     * Throws when the device cannot sign with it, leaving the choice as it
     * was. The session is kept.
     */
    public suspend fun setClientCertificate(
        serverId: String,
        alias: String?,
    )

    /** The active server, or null when none is chosen. */
    public suspend fun activeServer(): ServerSummary?

    /** The version of Beam the active server runs, asked of the server. */
    public suspend fun activeServerVersion(): String
}

/** Browsing the catalog. */
public interface CatalogRepository {
    /** One page of the catalog, filtered and sorted. */
    public suspend fun browse(query: BrowseQuery): MediaPage

    /** Everything a detail screen shows for one title. */
    public suspend fun detail(mediaId: String): MediaDetail

    /** One page of the collections the library's films are in, by name. */
    public suspend fun collections(
        first: UInt,
        after: String?,
    ): CollectionPage

    /** One collection, with its films in release order. */
    public suspend fun collection(collectionId: String): CollectionDetail

    /** One page of the people the library credits, by name: those [query] finds, or everyone. */
    public suspend fun people(
        query: String?,
        first: UInt,
        after: String?,
    ): PersonPage

    /** One person, with the titles they are credited on. */
    public suspend fun person(personId: String): PersonDetail

    /** Every genre in the catalog, for the filter chips. */
    public suspend fun genres(): List<String>

    /** The languages the catalog can be filtered by, or those of one library alone. */
    public suspend fun languages(libraryId: String?): MediaLanguages

    /** Every library on the server. */
    public suspend fun libraries(): List<LibrarySummary>

    /** The next playable episode after this one, across season boundaries. */
    public suspend fun upNext(
        showId: String,
        currentEpisodeId: String,
    ): EpisodeSummary?
}
