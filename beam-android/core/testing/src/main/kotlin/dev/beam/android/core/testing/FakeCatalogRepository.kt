package dev.beam.android.core.testing

import dev.beam.android.core.ffi.repository.CatalogRepository
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.CollectionDetail
import uniffi.beam_client_core.CollectionPage
import uniffi.beam_client_core.CollectionSummary
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaLanguages
import uniffi.beam_client_core.MediaPage
import uniffi.beam_client_core.PersonDetail
import uniffi.beam_client_core.PersonPage
import uniffi.beam_client_core.PersonSummary

/** A catalog that answers from memory. */
public class FakeCatalogRepository : CatalogRepository {
    /** Set to make every call throw, for testing failure rendering. */
    public var failWith: BeamException? = null

    /** Pages returned by [browse], in call order; the last repeats. */
    public var pages: List<MediaPage> = listOf(Fixtures.page())

    /** Details keyed by media id. */
    public var details: MutableMap<String, MediaDetail> = mutableMapOf()

    /** Genres returned by [genres]. */
    public var genreList: List<String> = listOf("Crime", "Drama", "Thriller")

    /** Languages returned by [languages]. */
    public var languageLists: MediaLanguages = MediaLanguages(audio = emptyList(), subtitle = emptyList())

    /** The library each [languages] call named, in order. */
    public val languageCalls: MutableList<String?> = mutableListOf()

    /** Libraries returned by [libraries]. */
    public var libraryList: List<LibrarySummary> = listOf(Fixtures.library())

    /** The episode [upNext] resolves to. */
    public var nextEpisode: EpisodeSummary? = null

    /** Every query [browse] was called with, in order. */
    public val browseCalls: MutableList<BrowseQuery> = mutableListOf()

    /**
     * The cursor every page reports, with a next page after it; null leaves
     * each page's own cursor and `hasNextPage` as [pages] carries them.
     *
     * Overrides whatever [pages] carries, so a paging test can be written
     * without constructing a page fixture per page.
     */
    public var nextCursor: String? = null

    /**
     * Set to make [genres] alone fail.
     *
     * Distinct from [failWith] because the genre chips and the catalog grid
     * are separate concerns: one failing must not be indistinguishable from
     * both failing.
     */
    public var genresFailWith: BeamException? = null

    override suspend fun browse(query: BrowseQuery): MediaPage {
        failWith?.let { throw it }
        browseCalls += query
        val page = pages.getOrElse(browseCalls.size - 1) { pages.last() }
        return nextCursor?.let { page.copy(endCursor = it, hasNextPage = true) } ?: page
    }

    override suspend fun detail(mediaId: String): MediaDetail {
        failWith?.let { throw it }
        return details[mediaId]
            ?: throw BeamException.NotFound("No title with id $mediaId", "about:blank")
    }

    /** The collections there are, by id; [collections] lists them in one page. */
    public var collectionDetails: MutableMap<String, CollectionDetail> = mutableMapOf()

    override suspend fun collections(
        first: UInt,
        after: String?,
    ): CollectionPage {
        failWith?.let { throw it }
        val summaries =
            collectionDetails.values.map {
                CollectionSummary(it.id, it.name, it.posterUrl, it.movies.size.toUInt())
            }
        return CollectionPage(summaries, endCursor = null, hasNextPage = false)
    }

    override suspend fun collection(collectionId: String): CollectionDetail {
        failWith?.let { throw it }
        return collectionDetails[collectionId]
            ?: throw BeamException.NotFound("No collection with id $collectionId", "about:blank")
    }

    /** The people there are, by id; [people] finds them by name, [peoplePageSize] at a time. */
    public var personDetails: MutableMap<String, PersonDetail> = mutableMapOf()

    /** How many people [people] answers with at once, whatever it is asked for. */
    public var peoplePageSize: Int = Int.MAX_VALUE

    /** Every `(query, after)` [people] was called with, in order. */
    public val peopleCalls: MutableList<Pair<String?, String?>> = mutableListOf()

    override suspend fun people(
        query: String?,
        first: UInt,
        after: String?,
    ): PersonPage {
        peopleCalls += query to after
        failWith?.let { throw it }
        val found = personDetails.values.filter { it.name.contains(query.orEmpty(), ignoreCase = true) }
        val from = after?.let { cursor -> found.indexOfFirst { it.id == cursor } + 1 } ?: 0
        val page = found.drop(from).take(peoplePageSize)
        return PersonPage(
            page.map { PersonSummary(it.id, it.name, it.profileUrl) },
            endCursor = page.lastOrNull()?.id,
            hasNextPage = from + page.size < found.size,
        )
    }

    override suspend fun person(personId: String): PersonDetail {
        failWith?.let { throw it }
        return personDetails[personId]
            ?: throw BeamException.NotFound("No person with id $personId", "about:blank")
    }

    override suspend fun genres(): List<String> {
        genresFailWith?.let { throw it }
        failWith?.let { throw it }
        return genreList
    }

    override suspend fun languages(libraryId: String?): MediaLanguages {
        languageCalls += libraryId
        failWith?.let { throw it }
        return languageLists
    }

    override suspend fun libraries(): List<LibrarySummary> {
        failWith?.let { throw it }
        return libraryList
    }

    /**
     * The episode after each episode, keyed by the current one: a series the
     * player can advance through more than once. [nextEpisode] answers for
     * any episode not listed here.
     */
    public val nextEpisodes: MutableMap<String, EpisodeSummary> = mutableMapOf()

    /** Every `(showId, currentEpisodeId)` [upNext] was asked about, in order. */
    public val upNextCalls: MutableList<Pair<String, String>> = mutableListOf()

    override suspend fun upNext(
        showId: String,
        currentEpisodeId: String,
    ): EpisodeSummary? {
        upNextCalls += showId to currentEpisodeId
        failWith?.let { throw it }
        return nextEpisodes[currentEpisodeId] ?: nextEpisode
    }
}
