// Media3's cache is @UnstableApi, like the rest of its DataSource surface.
@file:UnstableApi

package dev.beam.android.core.media.player

import android.content.Context
import androidx.core.net.toUri
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.cache.Cache
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import uniffi.beam_client_core.PlaybackPart
import uniffi.beam_client_core.preloadOpeningBytes
import java.io.File
import java.io.IOException

/**
 * The first bytes of episodes about to be played, by their URL and size: a file
 * replaced at the same path keeps its URL, and what is here outlives the app.
 *
 * A [cache] of its own and a small one: downloads are kept until the viewer
 * deletes them, and these until something newer needs the room.
 */
internal class Openings(
    private val cache: Cache,
    private val io: CoroutineDispatcher = Dispatchers.IO,
) {
    /** Reads what is here of [parts] first, and the rest from [upstream]. Writes nothing. */
    fun over(
        upstream: DataSource.Factory,
        parts: List<PlaybackPart>,
    ): DataSource.Factory = reading(upstream, parts).setCacheWriteDataSinkFactory(null)

    /**
     * Read the opening of [part] from [upstream] and keep it. What is here
     * already is not fetched again. Best effort: a film whose opening could
     * not be read, or whose size is not known, starts as any other does.
     *
     * Opened without an end, though only the beginning is read, so that the
     * length the server states is kept with it and the player has it too.
     */
    suspend fun read(
        part: PlaybackPart,
        upstream: DataSource.Factory,
    ) {
        if (part.sizeBytes == null) return
        runInterruptible(io) {
            val source = reading(upstream, listOf(part)).createDataSource()
            try {
                source.open(DataSpec(part.url.toUri()))
                val piece = ByteArray(PIECE_BYTES)
                var left = preloadOpeningBytes().toLong()
                while (left > 0L) {
                    val read = source.read(piece, 0, minOf(left, PIECE_BYTES.toLong()).toInt())
                    if (read == C.RESULT_END_OF_INPUT) break
                    left -= read
                    if (Thread.interrupted()) throw InterruptedException()
                }
            } catch (_: IOException) {
                // Its start fetches it, and says what is wrong.
            } finally {
                try {
                    source.close()
                } catch (_: IOException) {
                    // Nothing was kept, then.
                }
            }
        }
    }

    private fun reading(
        upstream: DataSource.Factory,
        parts: List<PlaybackPart>,
    ): CacheDataSource.Factory {
        val keys = parts.associate { it.url to keyOf(it) }
        return CacheDataSource
            .Factory()
            .setCache(cache)
            // Nothing is kept under a bare URL, so what is no part of these is not found.
            .setCacheKeyFactory { spec -> spec.uri.toString().let { keys[it] ?: it } }
            // The key goes with the request otherwise, and downloads are found by their URL.
            .setUpstreamDataSourceFactory(
                ResolvingDataSource.Factory(upstream) { it.buildUpon().setKey(null).build() },
            ).setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
    }

    internal companion object {
        /** Several openings of the core's size, with room to spare. */
        private const val MOST_BYTES = 32L * 1024L * 1024L

        private const val PIECE_BYTES = 64 * 1024

        /** What the opening of [part] is kept under. */
        fun keyOf(part: PlaybackPart): String = "${part.url}#${part.sizeBytes ?: "unknown"}"

        /** Where the system may take the room back. */
        fun inCacheOf(context: Context): Openings =
            Openings(
                SimpleCache(
                    File(context.cacheDir, "openings"),
                    LeastRecentlyUsedCacheEvictor(MOST_BYTES),
                    StandaloneDatabaseProvider(context),
                ),
            )
    }
}
