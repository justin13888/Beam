package dev.beam.android.feature.player

import android.content.ClipData
import android.content.Context
import android.os.Build
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.media.player.PlaybackHistory
import kotlinx.coroutines.launch
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.PlaybackReport

/**
 * What a viewer may hand to whoever runs the server, to say how playback went.
 *
 * It is made to be pasted in public. The core writes the text, and has no
 * field for a title, a file, an address or a credential.
 */
internal fun PlayerScreenState.report(
    history: PlaybackHistory,
    client: String,
    linkBps: ULong?,
    isMetered: Boolean,
): PlaybackReport {
    val source = playingSource()
    return PlaybackReport(
        client = client,
        container = source?.container,
        videoCodec = source?.videoCodec,
        audioCodec = source?.audioTracks?.firstOrNull()?.codec,
        height = source?.height,
        requiredBps = source?.requiredBps,
        linkBps = linkBps,
        isMetered = isMetered,
        firstPictureMs = history.firstPictureMs?.toULong(),
        positionMs = playback.positionMs.coerceAtLeast(0L).toULong(),
        stalls = history.stalls,
        retries = history.retries.toUInt(),
        stopped = history.stopped,
    )
}

/** The version holding the file that plays, as the catalogue lists it. */
internal fun PlayerScreenState.playingSource(): MediaSourceView? {
    val fileId = playback.part?.fileId ?: playback.request?.fileId ?: return null
    return sources.firstOrNull { it.holds(fileId) }
}

/** "Beam 1.2.3, Android 16". */
internal fun Context.describeClient(): String {
    val version = packageManager.getPackageInfo(packageName, 0).versionName
    return listOfNotNull("Beam", version).joinToString(" ") + ", Android ${Build.VERSION.RELEASE}"
}

/** Puts text on the clipboard as [label], and says [copied] where the system does not. */
@Composable
internal fun rememberCopier(
    @StringRes label: Int,
    @StringRes copied: Int,
): (read: suspend () -> String) -> Unit {
    val context = LocalContext.current
    val resources = LocalResources.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val isTelevision = LocalIsTelevision.current
    return remember(context, resources, clipboard, isTelevision) {
        { read ->
            scope.launch {
                clipboard.setClipEntry(ClipEntry(ClipData.newPlainText(resources.getString(label), read())))
                // From Android 13 a phone says so itself.
                if (isTelevision || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                    Toast.makeText(context, copied, Toast.LENGTH_SHORT).show()
                }
            }
        }
    }
}
