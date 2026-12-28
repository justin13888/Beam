package dev.beam.android.core.ffi.demo

import android.content.Context
import android.content.res.Resources
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.beam.android.core.ffi.R
import dev.beam.android.core.model.UserPreferences
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.DeviceSession
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.LibrarySummary
import uniffi.beam_client_core.SubtitleMode
import uniffi.beam_client_core.startPositionSecs
import javax.inject.Inject
import javax.inject.Singleton

/** Where the viewer got to in one file. */
internal data class DemoPlay(
    val positionSecs: Double,
    val durationSecs: Double,
    val completed: Boolean,
    val updatedAtUnix: Long,
) {
    val fraction: Double get() = (positionSecs / durationSecs).coerceIn(0.0, 1.0)
}

/**
 * Everything one visit to the demo knows and has changed.
 *
 * One object behind every demo repository, so that what one screen changes
 * the others show: a clip played to its end is in the history, a library
 * deleted in the admin area takes its titles out of browsing. Used from the
 * main thread only, where every view model and the player call from.
 *
 * [nowUnix] is the time, in seconds, that sample dates are set relative to.
 */
internal class DemoWorld(
    context: Context,
    val nowUnix: () -> Long,
) {
    val resources: Resources = context.resources
    val catalog = DemoCatalog(context)
    val startedAtUnix: Long = nowUnix()

    /** The settings, once the viewer has changed any in the demo; until then, the device's own. */
    val preferences = MutableStateFlow<UserPreferences?>(null)

    var languages =
        LanguagePreferences(
            audioLanguages = listOf("eng"),
            subtitleLanguages = emptyList(),
            subtitleMode = SubtitleMode.FORCED_ONLY,
        )

    // Addresses from the ranges kept for documentation, which no device has.
    val sessions =
        mutableListOf(
            DeviceSession(
                id = "${DEMO_ID_PREFIX}session-1",
                name = "Beam for Android",
                isCurrent = true,
                deviceHash = "demo-1",
                ip = "192.0.2.24",
                createdAtUnix = daysAgo(30),
                lastActiveUnix = startedAtUnix,
            ),
            DeviceSession(
                id = "${DEMO_ID_PREFIX}session-2",
                name = "Firefox on Linux",
                isCurrent = false,
                deviceHash = "demo-2",
                ip = "198.51.100.7",
                createdAtUnix = daysAgo(12),
                lastActiveUnix = daysAgo(3),
            ),
        )

    val libraries =
        mutableListOf(
            library(DemoCatalog.FILMS_ID, R.string.demo_library_films, R.string.demo_library_films_description),
            library(DemoCatalog.SERIES_ID, R.string.demo_library_series, R.string.demo_library_series_description),
        )

    /** The titles of the libraries that are still there. */
    val titles: List<DemoTitle>
        get() = catalog.titles.filter { title -> libraries.any { it.id == title.libraryId } }

    /** What has been played, by file. */
    private val plays = mutableMapOf<String, DemoPlay>()

    /** The films and episodes watched to the end, or marked so. */
    private val watched = mutableSetOf<String>()

    init {
        val films = catalog.titles.filter { it.film != null }.associateBy { it.id }
        val firstEpisode =
            catalog.titles
                .first { it.episodes.isNotEmpty() }
                .playables
                .first()
        // Something to resume, something finished, and a series to go on with.
        play(films.getValue("${DEMO_ID_PREFIX}sintel").playables.single(), SINTEL_RESUME_SECS, daysAgo(1))
        play(firstEpisode, firstEpisode.file.clip.durationSecs, daysAgo(2))
        films.getValue("${DEMO_ID_PREFIX}big-buck-bunny").playables.single().let { bunny ->
            play(bunny, bunny.file.clip.durationSecs, daysAgo(4))
        }
    }

    fun daysAgo(days: Long): Long = startedAtUnix - days * SECS_PER_DAY

    fun title(id: String): DemoTitle = titles.firstOrNull { it.id == id } ?: throw missing(id)

    /** The film or episode [id]; a series has no file of its own, so it is not one. */
    fun playable(id: String): DemoPlayable =
        titles.flatMap { it.playables }.firstOrNull { it.id == id } ?: throw missing(id)

    fun file(fileId: String): DemoFile =
        titles.flatMap { it.playables }.firstOrNull { it.file.id == fileId }?.file ?: throw missing(fileId)

    fun isWatched(playable: DemoPlayable): Boolean = playable.id in watched

    /** The last play of [playable]; null for one never started, or since marked. */
    fun playOf(playable: DemoPlayable): DemoPlay? = plays[playable.file.id]

    /** Where to resume [playable]: 0 for one not started or finished, as a server answers it. */
    fun resumePositionSecs(playable: DemoPlayable): Double =
        playOf(playable)?.takeUnless { it.completed }?.positionSecs ?: 0.0

    /** Where the viewer has got to in [fileId], as a server records it. */
    fun report(
        fileId: String,
        positionSecs: Double,
    ) {
        val playable = titles.flatMap { it.playables }.firstOrNull { it.file.id == fileId } ?: return
        play(playable, positionSecs, nowUnix())
    }

    /**
     * Mark every film or episode [id] covers -- itself, or a season's or a
     * series' episodes -- watched or not. Either way there is nothing left to
     * resume.
     */
    fun mark(
        id: String,
        isWatched: Boolean,
    ) {
        val marked =
            titles
                .firstOrNull { it.id == id || (it.episodes.isNotEmpty() && it.seasonId == id) }
                ?.playables
                ?: listOf(playable(id))
        marked.forEach { playable ->
            if (isWatched) watched += playable.id else watched -= playable.id
            if (plays[playable.file.id]?.completed != true || !isWatched) plays -= playable.file.id
        }
    }

    private fun play(
        playable: DemoPlayable,
        positionSecs: Double,
        atUnix: Long,
    ) {
        val duration = playable.file.clip.durationSecs
        // The core starts a title over from where a server calls it finished,
        // so its rule is also what says a clip has been watched to the end.
        val completed = positionSecs > 0.0 && startPositionSecs(positionSecs, duration) == 0.0
        if (completed) watched += playable.id
        plays[playable.file.id] = DemoPlay(positionSecs, duration, completed, atUnix)
    }

    private fun library(
        id: String,
        name: Int,
        description: Int,
    ): LibrarySummary {
        val files =
            catalog.titles
                .filter { it.libraryId == id }
                .sumOf { it.playables.size }
                .toUInt()
        return LibrarySummary(
            id = id,
            name = resources.getString(name),
            description = resources.getString(description),
            size = files,
            lastScanFileCount = files,
            lastScanStartedAtUnix = daysAgo(1),
            lastScanFinishedAtUnix = daysAgo(1) + 2,
        )
    }

    companion object {
        private const val SECS_PER_DAY = 86_400L
        private const val SINTEL_RESUME_SECS = 20.0

        fun missing(id: String) = BeamException.NotFound("Nothing in the demo is called $id", "about:blank")
    }
}

/** Holds the current visit's [DemoWorld], and starts another when the demo is entered again. */
@Singleton
internal class DemoWorlds
    @Inject
    constructor(
        private val mode: DemoMode,
        @param:ApplicationContext private val context: Context,
    ) {
        private var current: Pair<Int, DemoWorld>? = null

        val world: DemoWorld
            get() {
                current?.let { (visit, world) -> if (visit == mode.visit) return world }
                return DemoWorld(context) { System.currentTimeMillis() / MILLIS_PER_SECOND }
                    .also { current = mode.visit to it }
            }

        private companion object {
            const val MILLIS_PER_SECOND = 1_000L
        }
    }

/** [first] of these after the cursor [after], which is the position the last page stopped at. */
internal fun <T> List<T>.demoPage(
    first: UInt?,
    after: String?,
): DemoPage<T> {
    val start = (after?.toIntOrNull() ?: 0).coerceIn(0, size)
    val end = first?.let { minOf(size.toLong(), start + it.toLong()).toInt() } ?: size
    val items = subList(start, end).toList()
    return DemoPage(items, end.toString().takeIf { items.isNotEmpty() }, end < size)
}

internal class DemoPage<T>(
    val items: List<T>,
    val endCursor: String?,
    val hasNextPage: Boolean,
)
