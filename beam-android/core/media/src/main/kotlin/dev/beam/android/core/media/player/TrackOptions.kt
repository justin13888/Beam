package dev.beam.android.core.media.player

import android.content.res.Resources
import androidx.media3.common.Tracks
import dev.beam.android.core.media.R
import uniffi.beam_client_core.SubtitleTrackView

/** Stable identity for one track within a group. */
internal fun trackId(
    group: Tracks.Group,
    index: Int,
): String {
    val format = group.getTrackFormat(index)
    // `Format.id` is absent often enough that it cannot be the identity on its
    // own; the group and index disambiguate the rest.
    return format.id ?: "${group.type}:$index"
}

/**
 * The tracks of [trackType], labelled for the picker in the language of
 * [resources].
 */
internal fun Tracks.optionsOfType(
    trackType: Int,
    resources: Resources,
): List<TrackOption> =
    groups.filter { it.type == trackType }.flatMap { group ->
        (0 until group.length).map { index ->
            val format = group.getTrackFormat(index)
            TrackOption(
                id = trackId(group, index),
                label =
                    format.label
                        ?: format.language?.let(::languageName)
                        ?: resources.getString(R.string.media_track_numbered, index + 1),
                language = format.language,
                isSelected = group.isTrackSelected(index),
                isSupported = group.isTrackSupported(index),
            )
        }
    }

/**
 * The subtitle files among these that the player cannot draw, listed as
 * unsupported so a viewer who knows a file is there can see why it is not
 * offered. The rest are the player's own tracks, listed by [optionsOfType].
 */
internal fun List<SubtitleTrackView>.unsupportedOptions(resources: Resources): List<TrackOption> =
    filter { sidecarSubtitle(it, resources) == null }.mapIndexed { index, track ->
        TrackOption(
            id = sidecarTrackId(track.sidecarId ?: "unsupported-$index"),
            label = subtitleLabel(track, resources) ?: resources.getString(R.string.media_track_numbered, index + 1),
            language = track.language,
            isSelected = false,
            isSupported = false,
        )
    }
