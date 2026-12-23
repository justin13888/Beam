package dev.beam.android.core.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Tv
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.WatchProgressBar
import uniffi.beam_client_core.ContinueWatchingEntry

/**
 * A resume tile: a landscape still with a progress bar and time remaining.
 *
 * Landscape rather than a poster because these are episodes as often as films,
 * and because the point of the row is "carry on from here", which an
 * episode still communicates better than cover art.
 *
 * The row carries its own title and artwork (issue #188); a record built
 * without them still renders, with `media` unset, rather than dropping the
 * row. A next-up row -- the next episode of a show, from its start -- says so
 * instead of a time remaining it does not have.
 */
@Composable
public fun ContinueWatchingCard(
    entry: ContinueWatchingEntry,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val title = entry.media?.title ?: stringResource(R.string.continue_watching_fallback_title)
    // A next-up row starts its episode from the beginning, so it has no time
    // remaining to show; it says which episode is next instead.
    val progressLabel =
        if (entry.isNextUp) {
            stringResource(R.string.continue_watching_next_episode)
        } else {
            Format.remaining(entry.positionSecs, entry.durationSecs).asString()
        }
    val episodeNumber =
        entry.episode
            ?.episodeNumber
            ?.takeIf { it > 0u }
            ?.let { stringResource(R.string.continue_watching_episode_number, it.toLong()) }
    val episodeLabel =
        entry.episode?.let { episode ->
            listOfNotNull(
                episodeNumber,
                episode.title.takeIf { it.isNotBlank() },
            ).joinToString(" ").takeIf { it.isNotEmpty() }
        }
    val subtitle = listOfNotNull(episodeLabel, progressLabel.takeIf { it.isNotEmpty() }).joinToString(" · ")
    val descriptionId =
        if (entry.isNextUp) R.string.continue_watching_play else R.string.continue_watching_resume
    val description = stringResource(descriptionId, title, subtitle)

    Column(
        modifier =
            modifier
                .width(BeamSizes.ThumbnailWidth)
                .clickable(role = Role.Button, onClick = onClick)
                .semantics(mergeDescendants = true) {
                    contentDescription = description
                }.padding(bottom = BeamSpacing.Small),
    ) {
        Box(contentAlignment = Alignment.BottomStart) {
            Artwork(
                url =
                    entry.episode?.thumbnailUrl ?: entry.media?.backdropUrl
                        ?: entry.media?.posterUrl,
                aspectRatio = BeamSizes.ThumbnailAspectRatio,
                fallbackIcon = Icons.Rounded.Tv,
            )
            WatchProgressBar(
                progress = entry.progressFraction?.toFloat() ?: 0f,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(top = BeamSpacing.Small),
        )
        if (subtitle.isNotBlank()) {
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
