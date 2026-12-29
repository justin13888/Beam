package dev.beam.android.core.ffi

import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.SelectionReason

/**
 * Why the core chose a source, phrased for the viewer.
 *
 * The core says *which* rule chose it and leaves the words to each client, so
 * the sentence is read from this app's resources in the viewer's language
 * (#544). Exhaustive with no `else`, so a new reason cannot reach a screen
 * unphrased.
 */
public fun SelectionReason.asUiText(): UiText =
    when (this) {
        is SelectionReason.Chosen -> {
            uiText(R.string.selection_chosen)
        }

        is SelectionReason.Highest -> {
            uiText(R.string.selection_highest)
        }

        is SelectionReason.Smallest -> {
            uiText(R.string.selection_smallest)
        }

        is SelectionReason.BestForScreen -> {
            uiText(R.string.selection_best_for_screen)
        }

        is SelectionReason.LowestAboveScreen -> {
            uiText(R.string.selection_lowest_above_screen)
        }

        is SelectionReason.FitsLink -> {
            uiText(R.string.selection_fits_link)
        }

        is SelectionReason.NoneFitsLink -> {
            uiText(R.string.selection_none_fits_link)
        }

        is SelectionReason.Downgraded -> {
            height?.let { uiText(R.string.selection_downgraded_to, it.toLong()) }
                ?: uiText(R.string.selection_downgraded)
        }
    }

/**
 * Why a source cannot be played here, or was not chosen, phrased for the
 * viewer from the parameters the core gives with it.
 *
 * Codec and container names come from the core already upper-cased; they are
 * identifiers, so they are inserted as they are rather than translated.
 */
public fun RejectionCause.asUiText(): UiText =
    when (this) {
        is RejectionCause.DiscStructureUnsupported -> {
            uiText(R.string.rejection_disc_structure)
        }

        is RejectionCause.ContainerUnsupported -> {
            uiText(R.string.rejection_container, container)
        }

        is RejectionCause.NoVideoStream -> {
            uiText(R.string.rejection_no_video)
        }

        is RejectionCause.VideoCodecUnsupported -> {
            uiText(R.string.rejection_video_codec, codec)
        }

        is RejectionCause.ResolutionExceedsDecoder -> {
            uiText(R.string.rejection_resolution, codec, width.toLong(), height.toLong())
        }

        is RejectionCause.BitrateExceedsDecoder -> {
            uiText(R.string.rejection_bitrate, codec, megabitsPerSecond.toLong())
        }

        is RejectionCause.HdrUnsupported -> {
            uiText(R.string.rejection_hdr, hdrFormat)
        }

        is RejectionCause.AudioCodecUnsupported -> {
            uiText(R.string.rejection_audio_codec, codecs.joinToString(", "))
        }

        is RejectionCause.SoftwareDecodeDisabled -> {
            uiText(R.string.rejection_software_disabled, codec)
        }

        is RejectionCause.NoLongerAvailable -> {
            uiText(R.string.rejection_no_longer_available)
        }

        is RejectionCause.NotBestMatch -> {
            uiText(R.string.rejection_not_best_match)
        }

        is RejectionCause.ExceedsLink -> {
            uiText(R.string.rejection_exceeds_link, requiredBps.wholeMegabits())
        }
    }

/** What a version needs of a connection: "Needs 10 Mbit/s". */
public fun MediaSourceView.requiredSpeed(): UiText? =
    requiredBps?.let { uiText(R.string.source_needs_speed, it.wholeMegabits()) }

/** Rounded up, so that a version never reads as asking less than it does. */
private fun ULong.wholeMegabits(): Long = ((this + BITS_PER_MEGABIT - 1uL) / BITS_PER_MEGABIT).toLong()

private const val BITS_PER_MEGABIT = 1_000_000uL
