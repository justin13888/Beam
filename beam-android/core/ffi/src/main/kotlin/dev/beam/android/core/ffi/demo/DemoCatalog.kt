package dev.beam.android.core.ffi.demo

import android.content.Context
import android.content.res.Resources
import androidx.annotation.DrawableRes
import androidx.annotation.RawRes
import androidx.annotation.StringRes
import dev.beam.android.core.ffi.R
import uniffi.beam_client_core.AudioTrackView
import uniffi.beam_client_core.MediaKind
import uniffi.beam_client_core.MediaSourceView

/** A bundled clip, as the file behind one title. */
internal class DemoFile(
    val id: String,
    val clip: DemoClip,
)

/** Something that plays: a film, or one episode of a series. */
internal class DemoPlayable(
    /** The film's or the episode's own identifier. */
    val id: String,
    val file: DemoFile,
)

/** One episode of a demo series. */
internal class DemoEpisode(
    val number: UInt,
    val title: String,
    val description: String,
    val stillUrl: String,
    val airDate: String,
    val playable: DemoPlayable,
)

/** One title in the demo's catalog. */
internal class DemoTitle(
    val id: String,
    val libraryId: String,
    val title: String,
    val year: UInt,
    val description: String,
    val posterUrl: String,
    val genres: List<String>,
    val runtimeMinutes: UInt,
    val rating: UInt,
    /** A film's own file; null for a series. */
    val film: DemoPlayable? = null,
    /** A series' one season; empty for a film. */
    val episodes: List<DemoEpisode> = emptyList(),
) {
    val kind: MediaKind = if (film != null) MediaKind.MOVIE else MediaKind.SHOW

    /** The identifier of a series' one season. */
    val seasonId: String = "$id/season-1"

    val playables: List<DemoPlayable> = listOfNotNull(film) + episodes.map { it.playable }
}

/** The clips the app carries. Every title plays one of them. */
internal enum class DemoClip(
    @param:RawRes val resource: Int,
    val durationSecs: Double,
) {
    BigBuckBunny(R.raw.demo_clip_big_buck_bunny, 33.0),
    Sintel(R.raw.demo_clip_sintel, 52.2),
}

/**
 * The demo's titles, all of them open films by the Blender Foundation and
 * Blender Studio. `docs/android/demo-mode.md` records where each clip and
 * picture came from; each title's description carries the attribution its
 * licence asks for, so the app itself gives it.
 *
 * Text comes from resources, and artwork and clips are addressed as resources
 * of this package, which the image loader and the player both open without the
 * network.
 */
internal class DemoCatalog(
    private val context: Context,
) {
    private val resources: Resources = context.resources

    val titles: List<DemoTitle> =
        listOf(
            film(
                slug = "big-buck-bunny",
                title = "Big Buck Bunny",
                year = 2008u,
                synopsis = R.string.demo_synopsis_big_buck_bunny,
                credit = R.string.demo_credit_big_buck_bunny,
                poster = R.drawable.demo_poster_big_buck_bunny,
                genres = listOf(R.string.demo_genre_animation, R.string.demo_genre_comedy),
                runtimeMinutes = 10u,
                rating = 65u,
                clip = DemoClip.BigBuckBunny,
            ),
            film(
                slug = "sintel",
                title = "Sintel",
                year = 2010u,
                synopsis = R.string.demo_synopsis_sintel,
                credit = R.string.demo_credit_sintel,
                poster = R.drawable.demo_poster_sintel,
                genres = listOf(R.string.demo_genre_animation, R.string.demo_genre_fantasy),
                runtimeMinutes = 15u,
                rating = 74u,
                clip = DemoClip.Sintel,
            ),
            film(
                slug = "tears-of-steel",
                title = "Tears of Steel",
                year = 2012u,
                synopsis = R.string.demo_synopsis_tears_of_steel,
                credit = R.string.demo_credit_tears_of_steel,
                poster = R.drawable.demo_poster_tears_of_steel,
                genres = listOf(R.string.demo_genre_science_fiction),
                runtimeMinutes = 12u,
                rating = 58u,
                clip = DemoClip.Sintel,
                playsAnotherFilm = true,
            ),
            film(
                slug = "cosmos-laundromat",
                title = "Cosmos Laundromat",
                year = 2015u,
                synopsis = R.string.demo_synopsis_cosmos_laundromat,
                credit = R.string.demo_credit_cosmos_laundromat,
                poster = R.drawable.demo_poster_cosmos_laundromat,
                genres = listOf(R.string.demo_genre_animation, R.string.demo_genre_drama),
                runtimeMinutes = 12u,
                rating = 72u,
                clip = DemoClip.Sintel,
                playsAnotherFilm = true,
            ),
            film(
                slug = "sprite-fright",
                title = "Sprite Fright",
                year = 2021u,
                synopsis = R.string.demo_synopsis_sprite_fright,
                credit = R.string.demo_credit_sprite_fright,
                poster = R.drawable.demo_poster_sprite_fright,
                genres = listOf(R.string.demo_genre_animation, R.string.demo_genre_comedy),
                runtimeMinutes = 10u,
                rating = 70u,
                clip = DemoClip.BigBuckBunny,
                playsAnotherFilm = true,
            ),
            caminandes(),
        )

    private fun film(
        slug: String,
        title: String,
        year: UInt,
        @StringRes synopsis: Int,
        @StringRes credit: Int,
        @DrawableRes poster: Int,
        genres: List<Int>,
        runtimeMinutes: UInt,
        rating: UInt,
        clip: DemoClip,
        playsAnotherFilm: Boolean = false,
    ): DemoTitle {
        val id = DEMO_ID_PREFIX + slug
        return DemoTitle(
            id = id,
            libraryId = FILMS_ID,
            title = title,
            year = year,
            description = description(synopsis, credit, clip.takeIf { playsAnotherFilm }),
            posterUrl = resourceUrl(poster),
            genres = genres.map(resources::getString),
            runtimeMinutes = runtimeMinutes,
            rating = rating,
            film = DemoPlayable(id, DemoFile("$id/file", clip)),
        )
    }

    private fun caminandes(): DemoTitle {
        val id = DEMO_ID_PREFIX + "caminandes"
        return DemoTitle(
            id = id,
            libraryId = SERIES_ID,
            title = "Caminandes",
            year = 2013u,
            description =
                description(
                    R.string.demo_synopsis_caminandes,
                    R.string.demo_credit_caminandes,
                    DemoClip.BigBuckBunny,
                ),
            posterUrl = resourceUrl(R.drawable.demo_poster_caminandes),
            genres = listOf(R.string.demo_genre_animation, R.string.demo_genre_comedy).map(resources::getString),
            runtimeMinutes = 2u,
            rating = 68u,
            episodes =
                listOf(
                    episode(id, 1u, "Llama Drama", R.string.demo_synopsis_caminandes_1, STILL_1, "2013-01-15"),
                    episode(id, 2u, "Gran Dillama", R.string.demo_synopsis_caminandes_2, STILL_2, "2013-11-22"),
                    episode(id, 3u, "Llamigos", R.string.demo_synopsis_caminandes_3, STILL_3, "2016-01-30"),
                ),
        )
    }

    private fun episode(
        showId: String,
        number: UInt,
        title: String,
        @StringRes synopsis: Int,
        @DrawableRes still: Int,
        airDate: String,
    ): DemoEpisode {
        val id = "$showId/episode-$number"
        return DemoEpisode(
            number = number,
            title = title,
            description = resources.getString(synopsis),
            stillUrl = resourceUrl(still),
            airDate = airDate,
            playable = DemoPlayable(id, DemoFile("$id/file", DemoClip.BigBuckBunny)),
        )
    }

    /** What the title is about, that its clip is another film's where it is, and whose work it is. */
    private fun description(
        @StringRes synopsis: Int,
        @StringRes credit: Int,
        otherClip: DemoClip?,
    ): String =
        listOfNotNull(
            resources.getString(synopsis),
            when (otherClip) {
                DemoClip.BigBuckBunny -> resources.getString(R.string.demo_plays_clip_of, "Big Buck Bunny")
                DemoClip.Sintel -> resources.getString(R.string.demo_plays_clip_of, "Sintel")
                null -> null
            },
            resources.getString(credit),
        ).joinToString("\n\n")

    /** [file] as a source to choose, play and list. */
    fun source(file: DemoFile): MediaSourceView {
        val bytes = resources.openRawResource(file.clip.resource).use { it.available() }.toULong()
        val url = clipUrl(file)
        return MediaSourceView(
            fileId = file.id,
            sizeBytes = bytes,
            durationSecs = file.clip.durationSecs,
            container = "mp4",
            mimeType = "video/mp4",
            videoCodec = "h264",
            width = 640u,
            height = 360u,
            bitRate = (bytes.toDouble() * BITS_PER_BYTE / file.clip.durationSecs).toULong(),
            hdrFormat = null,
            audioTracks = listOf(AudioTrackView("aac", "eng", 2u, true)),
            streamUrl = url,
            downloadUrl = url,
        )
    }

    /** Where the player reads [file] from. */
    fun clipUrl(file: DemoFile): String = resourceUrl(file.clip.resource)

    private fun resourceUrl(resource: Int): String = "android.resource://${context.packageName}/$resource"

    companion object {
        const val FILMS_ID = DEMO_ID_PREFIX + "library-films"
        const val SERIES_ID = DEMO_ID_PREFIX + "library-series"

        private const val BITS_PER_BYTE = 8
        private val STILL_1 = R.drawable.demo_still_caminandes_1
        private val STILL_2 = R.drawable.demo_still_caminandes_2
        private val STILL_3 = R.drawable.demo_still_caminandes_3
    }
}
