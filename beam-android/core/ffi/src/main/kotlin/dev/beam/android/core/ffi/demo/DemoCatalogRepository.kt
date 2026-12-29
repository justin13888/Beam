package dev.beam.android.core.ffi.demo

import dev.beam.android.core.ffi.repository.CatalogRepository
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.CollectionDetail
import uniffi.beam_client_core.CollectionPage
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaKind
import uniffi.beam_client_core.MediaLanguages
import uniffi.beam_client_core.MediaPage
import uniffi.beam_client_core.MediaSortField
import uniffi.beam_client_core.MediaSummary
import uniffi.beam_client_core.MediaTypeFilter
import uniffi.beam_client_core.PersonDetail
import uniffi.beam_client_core.PersonPage
import uniffi.beam_client_core.SeasonSummary
import uniffi.beam_client_core.SortOrder
import uniffi.beam_client_core.startPositionSecs
import javax.inject.Inject
import javax.inject.Singleton

/** Browsing the demo's titles, filtered and sorted as a server filters and sorts its own. */
@Singleton
internal class DemoCatalogRepository
    @Inject
    constructor(
        private val worlds: DemoWorlds,
    ) : CatalogRepository {
        override suspend fun browse(query: BrowseQuery): MediaPage {
            val world = worlds.world
            val page =
                world.titles
                    .filter { it.matches(query) }
                    .sortedWith(ordering(query))
                    .demoPage(query.first, query.after)
            return MediaPage(page.items.map(world::summary), page.endCursor, page.hasNextPage)
        }

        override suspend fun detail(mediaId: String): MediaDetail {
            val world = worlds.world
            val title = world.title(mediaId)
            val summary = world.summary(title)
            if (title.kind == MediaKind.MOVIE) return MediaDetail.Movie(summary)
            return MediaDetail.Show(
                summary,
                listOf(
                    SeasonSummary(
                        seasonNumber = 1u,
                        posterUrl = title.posterUrl,
                        episodeRuntimeMinutes = title.runtimeMinutes,
                        genres = title.genres,
                        episodes = title.episodes.map(world::summary),
                        id = title.seasonId,
                        played = summary.played,
                        watchedEpisodeCount = summary.watchedEpisodeCount,
                    ),
                ),
            )
        }

        // The demo's titles are in no collection and credit no one, so nothing
        // leads to either page.
        override suspend fun collections(
            first: UInt,
            after: String?,
        ): CollectionPage = CollectionPage(emptyList(), endCursor = null, hasNextPage = false)

        override suspend fun collection(collectionId: String): CollectionDetail = throw DemoWorld.missing(collectionId)

        override suspend fun people(
            query: String?,
            first: UInt,
            after: String?,
        ): PersonPage = PersonPage(emptyList(), endCursor = null, hasNextPage = false)

        override suspend fun person(personId: String): PersonDetail = throw DemoWorld.missing(personId)

        override suspend fun genres(): List<String> =
            worlds.world.titles
                .flatMap { it.genres }
                .distinct()
                .sorted()

        // Every clip has English audio and no subtitles, as `DemoCatalog.source`
        // describes them.
        override suspend fun languages(libraryId: String?): MediaLanguages =
            MediaLanguages(audio = listOf(AUDIO_LANGUAGE), subtitle = emptyList())

        override suspend fun libraries(): List<LibrarySummary> = worlds.world.libraries.toList()

        override suspend fun upNext(
            showId: String,
            currentEpisodeId: String,
        ): EpisodeSummary? {
            val world = worlds.world
            return world.title(showId).episodeAfter(currentEpisodeId)?.let(world::summary)
        }

        private fun DemoTitle.matches(query: BrowseQuery): Boolean =
            (query.libraryId == null || libraryId == query.libraryId) &&
                when (query.mediaType) {
                    MediaTypeFilter.MOVIE -> kind == MediaKind.MOVIE
                    MediaTypeFilter.SHOW -> kind == MediaKind.SHOW
                    null -> true
                } &&
                (query.genre == null || genres.any { it.equals(query.genre, ignoreCase = true) }) &&
                (query.year == null || year == query.year) &&
                (query.yearFrom?.let { year >= it } ?: true) &&
                (query.yearTo?.let { year <= it } ?: true) &&
                (query.minRating?.let { rating >= it } ?: true) &&
                (query.query?.let { title.contains(it.trim(), ignoreCase = true) } ?: true) &&
                (query.audioLanguage == null || query.audioLanguage == AUDIO_LANGUAGE) &&
                query.subtitleLanguage == null

        private fun ordering(query: BrowseQuery): Comparator<DemoTitle> {
            // The catalog is listed oldest first, which is also the order its
            // titles count as having been added in.
            val added =
                worlds.world.titles
                    .withIndex()
                    .associate { (index, title) -> title.id to index }
            val ascending =
                when (query.sortBy ?: MediaSortField.TITLE) {
                    MediaSortField.TITLE -> compareBy<DemoTitle> { it.title.lowercase() }
                    MediaSortField.YEAR -> compareBy { it.year }
                    MediaSortField.RATING -> compareBy { it.rating }
                    MediaSortField.DATE_ADDED -> compareBy { added.getValue(it.id) }
                    MediaSortField.RUNTIME -> compareBy { it.runtimeMinutes }
                }
            val directed = if (query.sortOrder == SortOrder.DESCENDING) ascending.reversed() else ascending
            return directed.thenBy { it.title }
        }

        private companion object {
            const val AUDIO_LANGUAGE = "en"
        }
    }

internal fun DemoTitle.episodeAfter(episodeId: String): DemoEpisode? =
    episodes.dropWhile { it.playable.id != episodeId }.getOrNull(1)

internal fun DemoWorld.summary(title: DemoTitle): MediaSummary {
    val resume = title.film?.let(::resumePositionSecs) ?: 0.0
    return MediaSummary(
        id = title.id,
        kind = title.kind,
        title = title.title,
        originalTitle = title.title,
        year = title.year,
        description = title.description,
        posterUrl = title.posterUrl,
        backdropUrl = null,
        genres = title.genres,
        runtimeMinutes = title.runtimeMinutes,
        tmdbRating = title.rating,
        fileId = title.film?.file?.id,
        seasonCount = if (title.episodes.isEmpty()) 0u else 1u,
        episodeCount = title.episodes.size.toUInt(),
        played = title.playables.all(::isWatched),
        resumePositionSecs = resume,
        startPositionSecs =
            startPositionSecs(
                resume,
                title.film
                    ?.file
                    ?.clip
                    ?.durationSecs,
            ),
        watchedEpisodeCount = title.episodes.count { isWatched(it.playable) }.toUInt(),
    )
}

internal fun DemoWorld.summary(episode: DemoEpisode): EpisodeSummary {
    val resume = resumePositionSecs(episode.playable)
    val duration = episode.playable.file.clip.durationSecs
    return EpisodeSummary(
        id = episode.playable.id,
        episodeNumber = episode.number,
        title = episode.title,
        description = episode.description,
        thumbnailUrl = episode.stillUrl,
        airDate = episode.airDate,
        durationSecs = duration,
        fileId = episode.playable.file.id,
        played = isWatched(episode.playable),
        resumePositionSecs = resume,
        startPositionSecs = startPositionSecs(resume, duration),
    )
}
