package dev.beam.android.core.ffi.demo

import android.app.Application
import android.content.Context
import android.net.Uri
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.test.runTest
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BrowseQuery
import uniffi.beam_client_core.CountRange
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.MediaDetail
import uniffi.beam_client_core.MediaSortField
import uniffi.beam_client_core.MediaSummary
import uniffi.beam_client_core.MediaTypeFilter
import uniffi.beam_client_core.QualityPolicy
import uniffi.beam_client_core.ScanJobState
import uniffi.beam_client_core.SortOrder
import uniffi.beam_client_core.UploadLimits
import uniffi.beam_client_core.UploadLimitsChange
import java.nio.ByteBuffer

/** What a visit to the demo shows and remembers, asked the way the screens ask it. */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class DemoContentTest {
    private val context: Context = ApplicationProvider.getApplicationContext()
    private val worlds = DemoWorlds(DemoMode().apply { enter() }, context)
    private val catalog = DemoCatalogRepository(worlds)
    private val playback = DemoPlaybackRepository(worlds)
    private val admin = DemoAdminRepository(worlds)

    private suspend fun titles(query: BrowseQuery): List<String> = catalog.browse(query).items.map { it.title }

    private suspend fun summary(id: String): MediaSummary =
        when (val detail = catalog.detail(id)) {
            is MediaDetail.Movie -> detail.summary
            is MediaDetail.Show -> detail.summary
        }

    @Test
    fun `filters, search and sorting narrow and order the titles`() =
        runTest {
            val all = titles(query())
            assertEquals(all.sortedBy { it.lowercase() }, all)

            assertEquals(listOf("Sintel"), titles(query(text = "sint")))
            assertEquals(listOf("Caminandes"), titles(query(type = MediaTypeFilter.SHOW)))
            assertEquals(listOf("Tears of Steel"), titles(query(yearFrom = 2011u, yearTo = 2012u)))
            val genre = catalog.genres().first()
            val inGenre = titles(query(genre = genre))
            assertTrue(inGenre.isNotEmpty() && inGenre.size < all.size)
            val spoken = catalog.languages(null).audio.single()
            assertEquals(all, titles(query().copy(audioLanguage = spoken)))
            assertEquals(emptyList<String>(), titles(query().copy(audioLanguage = "ja")))
            assertEquals(emptyList<String>(), titles(query().copy(subtitleLanguage = spoken)))

            val newest = catalog.browse(query(sortBy = MediaSortField.YEAR, order = SortOrder.DESCENDING)).items
            assertEquals(newest.map { it.year }.sortedByDescending { it }, newest.map { it.year })
        }

    @Test
    fun `pages follow on from each other without repeating or missing a title`() =
        runTest {
            val paged = mutableListOf<String>()
            var after: String? = null
            do {
                val page = catalog.browse(query(first = 4u, after = after))
                paged += page.items.map { it.title }
                after = page.endCursor
            } while (page.hasNextPage)

            assertEquals(titles(query()), paged)
        }

    @Test
    fun `everything that plays, plays from inside the app`() =
        runTest {
            val ids =
                catalog.browse(query()).items.flatMap { summary ->
                    when (val detail = catalog.detail(summary.id)) {
                        is MediaDetail.Movie -> listOf(detail.summary.id)
                        is MediaDetail.Show -> detail.seasons.flatMap { it.episodes }.map { it.id }
                    }
                }
            assertTrue(ids.isNotEmpty())
            ids.forEach { id ->
                val source = playback.selectSource(id, QualityPolicy.Highest, linkBps = null).source
                val plan = playback.playbackPlan(id, source.fileId)
                val uri = Uri.parse(plan.parts.single().url)
                assertEquals("android.resource", uri.scheme)
                assertEquals(context.packageName, uri.authority)
                context.contentResolver.openInputStream(uri)!!.use { assertTrue(it.read() >= 0) }
                assertEquals(emptyMap<String, String>(), plan.headers)
            }
        }

    @Test
    fun `playing part of a clip offers to resume it, and playing it out finishes it`() =
        runTest {
            val film = catalog.browse(query(text = "Cosmos")).items.single()
            val file = playback.sources(film.id).single()

            playback.reportProgress(file.fileId, 12.0, file.durationSecs, force = false)
            assertEquals(film.id, playback.continueWatching(null).first().mediaId)
            assertEquals(12.0, summary(film.id).startPositionSecs, 0.0)

            playback.reportProgress(file.fileId, file.durationSecs!!, file.durationSecs, force = true)
            assertFalse(playback.continueWatching(null).any { it.mediaId == film.id })
            assertTrue(summary(film.id).played)
            assertTrue(
                playback
                    .history(null, null)
                    .items
                    .first()
                    .let { it.mediaId == film.id && it.completed },
            )
        }

    @Test
    fun `finishing an episode offers the next one, until the series is done`() =
        runTest {
            val show = catalog.browse(query(type = MediaTypeFilter.SHOW)).items.single()
            val episodes = (catalog.detail(show.id) as MediaDetail.Show).seasons.single().episodes
            val row = playback.continueWatching(null).single { it.mediaId == show.id }
            assertTrue(row.isNextUp)
            assertEquals(episodes[1].id, row.episodeId)

            playback.markWatched(show.id)
            assertNull(playback.continueWatching(null).firstOrNull { it.mediaId == show.id })
            assertTrue(summary(show.id).played)
            assertNull(catalog.upNext(show.id, episodes.last().id))
        }

    @Test
    fun `the admin area's changes show in the rest of the demo`() =
        runTest {
            val series = catalog.libraries().last()
            admin.deleteLibrary(series.id)
            assertEquals(emptyList<String>(), titles(query(type = MediaTypeFilter.SHOW)))
            assertFalse(playback.history(null, null).items.any { it.episodeId != null })

            val unmatched = admin.enrichment(EnrichmentStatus.UNMATCHED, null, null).items.single()
            val candidate = admin.matchCandidates(unmatched.mediaId, null, null).first()
            admin.fixMatch(unmatched.mediaId, candidate.externalRef)
            assertEquals(0uL, admin.status().enrichment.unmatched)
        }

    @Test
    fun `a scan runs, finishes and is logged`() =
        runTest {
            var now = 1_800_000_000L
            val world = DemoWorld(context) { now }
            val desk = DemoAdmin(world)
            val library = world.libraries.first()
            assertNull(desk.scanJob(library.id))
            val eventsBefore = desk.events
            val logsBefore = desk.logs()

            desk.startScan(library.id)
            now += 1
            // Asked for again while it runs, it is still the one scan.
            desk.startScan(library.id)
            assertEquals(ScanJobState.RUNNING, desk.scanJob(library.id)?.state)
            assertEquals("nothing has finished yet", eventsBefore, desk.events)
            assertEquals(logsBefore, desk.logs())

            now += 60
            val job = desk.scanJob(library.id)
            assertEquals(ScanJobState.SUCCEEDED, job?.state)
            assertEquals(eventsBefore.size + 1, desk.events.size)
            assertEquals(library.id, desk.events.first().libraryId)
            assertEquals(job?.finishedAtUnix, desk.events.first().timestampUnix)
            assertEquals(logsBefore.size + 1, desk.logs().size)
        }

    @Test
    fun `the upload limits are changed, refused and reset as a server's are`() =
        runTest {
            val configured = admin.uploadLimits()
            val chosen = UploadLimits(serverKbps = null, perUserKbps = 500u)
            assertEquals(UploadLimitsChange.Made(chosen), admin.setUploadLimits(chosen))

            val outOfBounds = UploadLimits(serverKbps = 100_000_001u, perUserKbps = 499u)
            assertEquals(
                UploadLimitsChange.Refused(server = true, perUser = true),
                admin.setUploadLimits(outOfBounds),
            )
            assertEquals(chosen, admin.uploadLimits())

            assertEquals(configured, admin.clearUploadLimits())
            assertEquals(configured, admin.uploadLimits())
        }

    @Test
    fun `the library report's payload says what the report beside it says`() =
        runTest {
            admin.deleteLibrary(catalog.libraries().last().id)
            val preview = admin.libraryTelemetryPreview()
            assertEquals(CountRange.FROM1_TO9, preview.report.movies)
            assertEquals(CountRange.NONE, preview.report.shows)

            val payload = JSONObject(preview.payload)
            assertEquals(preview.report.serverVersion, payload.getString("server_version"))
            assertEquals(preview.report.generatedOn, payload.getString("generated_on"))
            val titles = payload.getJSONObject("titles")
            assertEquals("from_1_to_9", titles.getString("movies"))
            assertEquals("none", titles.getString("shows"))
            val codec = payload.getJSONObject("codecs").getJSONArray("video").getJSONObject(0)
            assertEquals(
                preview.report.videoCodecs
                    .single()
                    .name,
                codec.getString("name"),
            )
            assertEquals("under_100_gib", payload.getString("total_size"))
        }

    @Test
    fun `each clip is as long as it is said to be`() {
        DemoClip.entries.forEach { clip ->
            context.resources.openRawResource(clip.resource).use { stream ->
                val seconds = mp4DurationSecs(stream.readBytes())
                assertEquals(clip.name, seconds, clip.durationSecs, 0.5)
            }
        }
    }

    private fun query(
        text: String? = null,
        genre: String? = null,
        type: MediaTypeFilter? = null,
        yearFrom: UInt? = null,
        yearTo: UInt? = null,
        sortBy: MediaSortField? = null,
        order: SortOrder? = null,
        first: UInt? = null,
        after: String? = null,
    ) = BrowseQuery(
        first = first,
        after = after,
        sortBy = sortBy,
        sortOrder = order,
        mediaType = type,
        genre = genre,
        year = null,
        yearFrom = yearFrom,
        yearTo = yearTo,
        query = text,
        minRating = null,
        libraryId = null,
    )

    /** The length an MP4 gives itself, from its movie header (version 0, which ffmpeg writes). */
    private fun mp4DurationSecs(file: ByteArray): Double {
        val header = file.toString(Charsets.ISO_8859_1).indexOf("mvhd")
        val fields = ByteBuffer.wrap(file, header + 16, 8)
        val timescale = fields.int
        return fields.int.toDouble() / timescale
    }
}
