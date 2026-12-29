package dev.beam.android.feature.player

import android.content.Intent
import androidx.core.net.toUri

/** What another app is given to play: a link of its own, a title and a place to start. */
public data class ExternalPlayback(
    /** The media grant's link. It opens this one file for a few hours, and carries no session. */
    val url: String,
    /** What the other app may call it. */
    val title: String,
    /** Where to start, for the players that read it. */
    val positionMs: Long,
)

/**
 * The viewer's choice of app is the system's to offer: this names a video, and
 * any player that opens one from an address is listed.
 *
 * `title` and `position` are the extras VLC, MX Player and mpv read. A player
 * that reads neither starts at the beginning.
 */
internal fun ExternalPlayback.intent(): Intent =
    Intent(Intent.ACTION_VIEW)
        .setDataAndType(url.toUri(), "video/*")
        .putExtra("title", title)
        .putExtra("position", positionMs.toInt())
