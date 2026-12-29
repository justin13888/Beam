// Media3's DataSource surface is @UnstableApi, as in ExoBeamPlayer.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec

/** Told, on the thread that reads, what the player's reads show of a file. */
internal interface ReadListener {
    /** [url] is [totalBytes] long. */
    fun onLength(
        url: String,
        totalBytes: Long,
    )

    /** Some of [url] has been read. */
    fun onRead(url: String)
}

/** [upstream], with [listener] told what comes of it. */
internal class WatchedDataSource(
    private val upstream: DataSource,
    private val listener: ReadListener,
) : DataSource by upstream {
    private var url = ""

    override fun open(dataSpec: DataSpec): Long {
        url = dataSpec.uri.toString()
        return upstream.open(dataSpec).also { length ->
            // A read with an end of its own says nothing of the file's.
            if (length != C.LENGTH_UNSET.toLong() && dataSpec.length == C.LENGTH_UNSET.toLong()) {
                listener.onLength(url, dataSpec.position + length)
            }
        }
    }

    override fun read(
        buffer: ByteArray,
        offset: Int,
        length: Int,
    ): Int =
        upstream.read(buffer, offset, length).also { read ->
            if (read > 0) listener.onRead(url)
        }

    // Java's default methods are not delegated.
    override fun getResponseHeaders(): Map<String, List<String>> = upstream.responseHeaders
}
