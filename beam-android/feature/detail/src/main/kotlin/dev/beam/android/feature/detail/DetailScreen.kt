package dev.beam.android.feature.detail

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.CheckCircleOutline
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.designsystem.component.Artwork
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.designsystem.component.MetaBadge
import dev.beam.android.core.designsystem.component.MetaBadgeRow
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.ui.Format
import dev.beam.android.core.ui.PosterCard
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.remotePlace
import dev.beam.android.core.ui.remoteRow
import dev.beam.android.core.ui.remoteStop
import dev.beam.android.core.ui.resolve
import uniffi.beam_client_core.CreditedPerson
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.MediaSourceView

/** One title's page, wired to its view model. */
@Composable
public fun DetailRoute(
    onPlay: (PlaybackRequest) -> Unit,
    modifier: Modifier = Modifier,
    onOpenPerson: (String) -> Unit = {},
    onOpenCollection: (String) -> Unit = {},
    viewModel: DetailViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    // On every return -- from the player above it on the back stack, or from
    // the background -- so Play starts from the server's current resume point.
    LifecycleResumeEffect(viewModel) {
        viewModel.onShown()
        onPauseOrDispose { viewModel.onHidden() }
    }
    DetailScreen(
        state = state,
        onPlay = onPlay,
        onSelectSeason = viewModel::selectSeason,
        onPickSource = { viewModel.setPickingSource(true) },
        onDismissPicker = { viewModel.setPickingSource(false) },
        onDownload = viewModel::download,
        onMessageShown = viewModel::clearMessage,
        onRetry = viewModel::refresh,
        modifier = modifier,
        onSetWatched = viewModel::setWatched,
        onMeasureLink = viewModel::measureLink,
        onOpenPerson = onOpenPerson,
        onOpenCollection = onOpenCollection,
    )
}

/** One title's page, as a function of its state. */
@Composable
internal fun DetailScreen(
    state: LoadState<DetailUiState>,
    onPlay: (PlaybackRequest) -> Unit,
    onSelectSeason: (UInt) -> Unit,
    onPickSource: () -> Unit,
    onDismissPicker: () -> Unit,
    onDownload: (fileId: String, title: String, subtitle: String?) -> Unit,
    onMessageShown: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    onSetWatched: (id: String, watched: Boolean) -> Unit = { _, _ -> },
    onMeasureLink: () -> Unit = {},
    onOpenPerson: (String) -> Unit = {},
    onOpenCollection: (String) -> Unit = {},
) {
    val content = state.valueOrNull
    val snackbarHost = remember { SnackbarHostState() }
    val resources = LocalResources.current

    // Shown once and then cleared, so a configuration change does not replay a
    // confirmation the viewer has already read.
    LaunchedEffect(content?.message) {
        content?.message?.let { message ->
            snackbarHost.showSnackbar(message.resolve(resources))
            onMessageShown()
        }
    }

    Box(modifier = modifier.fillMaxSize()) {
        when {
            content != null -> {
                DetailContent(
                    state = content,
                    onPlay = onPlay,
                    onSelectSeason = onSelectSeason,
                    onPickSource = onPickSource,
                    onDismissPicker = onDismissPicker,
                    onDownload = onDownload,
                    onSetWatched = onSetWatched,
                    onMeasureLink = onMeasureLink,
                    onOpenPerson = onOpenPerson,
                    onOpenCollection = onOpenCollection,
                )
            }

            state is LoadState.Failure -> {
                BeamErrorState(
                    message = state.message.asString(),
                    onRetry = onRetry.takeIf { state.retryable },
                    // Its own, not the content's: a retry that works takes
                    // this button away, and the page then places the remote.
                    modifier = Modifier.clearOfNavigationBar().entryFocus(rememberEntryFocus()),
                )
            }

            else -> {
                BeamLoading()
            }
        }

        // Last, so it is drawn over the list's rows, which are opaque.
        SnackbarHost(
            hostState = snackbarHost,
            modifier = Modifier.align(Alignment.BottomCenter).clearOfNavigationBar(),
        )
    }
}

@Composable
private fun DetailContent(
    state: DetailUiState,
    onPlay: (PlaybackRequest) -> Unit,
    onSelectSeason: (UInt) -> Unit,
    onPickSource: () -> Unit,
    onDismissPicker: () -> Unit,
    onDownload: (fileId: String, title: String, subtitle: String?) -> Unit,
    onSetWatched: (id: String, watched: Boolean) -> Unit,
    onMeasureLink: () -> Unit,
    onOpenPerson: (String) -> Unit,
    onOpenCollection: (String) -> Unit,
) {
    val summary = state.summary

    if (state.isPickingSource) {
        SourcePicker(
            sources = state.sources,
            selection = state.selection,
            onPick = { source: MediaSourceView ->
                onDismissPicker()
                // The one place a file is chosen by hand before playback: the
                // player pins it, so a stall never swaps it for a smaller one.
                onPlay(state.playPicked(source))
            },
            onDismiss = onDismissPicker,
            offersMeasuring = state.offersMeasuring,
            isMeasuring = state.isMeasuring,
            onMeasure = onMeasureLink,
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize().entryFocus(rememberEntryFocus()),
        contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge)),
    ) {
        item(key = "backdrop") {
            Artwork(
                url = summary.backdropUrl ?: summary.posterUrl,
                aspectRatio = BeamSizes.ThumbnailAspectRatio,
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .height(BeamSizes.BackdropHeight),
            )
        }

        item(key = "heading") {
            Column(
                modifier = Modifier.padding(BeamSpacing.Medium),
                verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
            ) {
                Text(
                    text = summary.title,
                    style = MaterialTheme.typography.headlineSmall,
                    modifier = Modifier.semantics { heading() },
                )
                if (!summary.originalTitle.isNullOrBlank() &&
                    summary.originalTitle != summary.title
                ) {
                    Text(
                        text = summary.originalTitle!!,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                MetaBadgeRow(
                    labels =
                        listOfNotNull(
                            summary.year?.toString(),
                            Format.runtime(summary.runtimeMinutes).asString().takeIf(String::isNotEmpty),
                            summary.tmdbRating?.let { stringResource(R.string.detail_rating_percent, it.toLong()) },
                            watchedLabel(state)?.asString(),
                        ),
                )
            }
        }

        item(key = "actions") {
            Actions(
                state = state,
                onPlay = onPlay,
                onPickSource = onPickSource,
                onDownload = onDownload,
                onSetWatched = onSetWatched,
            )
        }

        if (state.isSoftwareOnly) {
            item(key = "software-warning") {
                Text(
                    // Said plainly rather than buried in the picker: the
                    // viewer is about to start something that will stutter and
                    // drain the battery, and the alternative is one tap away.
                    text = stringResource(R.string.detail_software_warning),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(horizontal = BeamSpacing.Medium),
                )
            }
        }

        summary.description?.takeIf(String::isNotBlank)?.let { description ->
            item(key = "description") {
                Text(
                    text = description,
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.remoteStop().padding(BeamSpacing.Medium),
                )
            }
        }

        state.collection?.let { collection ->
            item(key = "collection") {
                TextButton(
                    onClick = { onOpenCollection(collection.id) },
                    modifier = Modifier.padding(horizontal = BeamSpacing.Small),
                ) {
                    Text(stringResource(R.string.detail_part_of_collection, collection.name))
                }
            }
        }

        if (summary.genres.isNotEmpty()) {
            item(key = "genres") {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
                    horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
                ) {
                    // A caption, not a chip: a chip with nothing to do is a
                    // button a screen reader announces and that does nothing.
                    items(summary.genres, key = { it }) { genre -> MetaBadge(text = genre) }
                }
            }
        }

        if (state.seasons.isNotEmpty()) {
            item(key = "seasons") {
                LazyRow(
                    modifier = Modifier.remoteRow(),
                    contentPadding = PaddingValues(BeamSpacing.Medium),
                    horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
                ) {
                    // A Long, not the season's UInt: a lazy list saves its
                    // items' state under their keys, and a key must be a type
                    // a Bundle can hold, which an unsigned boxed value is not.
                    items(state.seasons, key = { it.seasonNumber.toLong() }) { season ->
                        FilterChip(
                            selected = season.seasonNumber == state.selectedSeason,
                            onClick = { onSelectSeason(season.seasonNumber) },
                            label = { Text(stringResource(R.string.detail_season, season.seasonNumber.toLong())) },
                        )
                    }
                }
            }

            item(key = "episodes-header") {
                // The whole season at once: the usual way to catch a library
                // up with what was watched before Beam knew about it.
                val season =
                    state.seasons
                        .firstOrNull { it.seasonNumber == state.selectedSeason }
                        ?.takeIf { it.id.isNotEmpty() }
                SectionHeader(
                    title = stringResource(R.string.detail_episodes),
                    actionLabel =
                        season?.let {
                            stringResource(
                                if (it.played) {
                                    R.string.detail_mark_season_unwatched
                                } else {
                                    R.string.detail_mark_season_watched
                                },
                            )
                        },
                    onAction = season?.let { shown -> { onSetWatched(shown.id, !shown.played) } },
                )
            }

            items(state.episodes, key = { it.id }) { episode ->
                EpisodeRow(
                    episode = episode,
                    onPlay = { state.playEpisode(episode)?.let(onPlay) },
                    onToggleWatched = { onSetWatched(episode.id, !episode.played) },
                )
            }
        }

        people("cast", R.string.detail_cast, state.cast, onOpenPerson)
        people("crew", R.string.detail_crew, state.crew, onOpenPerson)
    }
}

/** A row of the people a title credits, or nothing where none is known. */
private fun LazyListScope.people(
    section: String,
    heading: Int,
    people: List<CreditedPerson>,
    onOpenPerson: (String) -> Unit,
) {
    if (people.isEmpty()) return
    item(key = "$section-header") { SectionHeader(title = stringResource(heading)) }
    item(key = section) {
        LazyRow(
            modifier = Modifier.remoteRow(),
            contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Compact),
        ) {
            items(people, key = { it.personId }) { person ->
                PosterCard(
                    name = person.name,
                    details = person.roles.joinToString(),
                    artworkUrl = person.profileUrl,
                    onClick = { onOpenPerson(person.personId) },
                    modifier = Modifier.width(BeamSizes.PosterWidth),
                    fallbackIcon = Icons.Rounded.Person,
                )
            }
        }
    }
}

@Composable
private fun Actions(
    state: DetailUiState,
    onPlay: (PlaybackRequest) -> Unit,
    onPickSource: () -> Unit,
    onDownload: (fileId: String, title: String, subtitle: String?) -> Unit,
    onSetWatched: (id: String, watched: Boolean) -> Unit,
) {
    val playable = state.selection?.source
    // A flow, so at a large font scale the icon buttons move to a line of their
    // own instead of squeezing Play until its label breaks mid-word.
    FlowRow(
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(horizontal = BeamSpacing.Medium),
        horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        verticalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
    ) {
        Button(
            onClick = { state.play()?.let(onPlay) },
            enabled = playable != null,
            modifier = Modifier.weight(1f),
        ) {
            Icon(Icons.Rounded.PlayArrow, contentDescription = null)
            Text(
                text =
                    stringResource(
                        when {
                            playable == null -> R.string.detail_action_unavailable
                            state.playsOffline && state.canResume -> R.string.detail_action_resume_offline
                            state.playsOffline -> R.string.detail_action_play_offline
                            state.canResume -> R.string.detail_action_resume
                            else -> R.string.detail_action_play
                        },
                    ),
                modifier = Modifier.padding(start = BeamSpacing.Small),
            )
        }

        // Starting over stays an explicit choice: Play resumes, this does not.
        if (playable != null && state.canResume) {
            OutlinedButton(onClick = { state.play(fromBeginning = true)?.let(onPlay) }) {
                Icon(Icons.Rounded.Replay, contentDescription = stringResource(R.string.detail_play_from_beginning))
            }
        }

        // Offered for whichever file would play, so downloading and playing
        // never disagree about which one the viewer meant. Not on a television,
        // which has no downloads.
        playable?.takeUnless { LocalIsTelevision.current }?.let { source ->
            OutlinedButton(
                onClick = { onDownload(source.fileId, state.summary.title, null) },
            ) {
                Icon(Icons.Rounded.Download, contentDescription = stringResource(R.string.detail_download_for_offline))
            }
        }

        if (state.sources.size > 1) {
            OutlinedButton(onClick = onPickSource) {
                Icon(Icons.Rounded.Tune, contentDescription = stringResource(R.string.detail_choose_source))
            }
        }

        // The whole title: a film, or every episode of a series.
        val played = state.summary.played
        OutlinedButton(onClick = { onSetWatched(state.summary.id, !played) }) {
            Icon(
                imageVector = if (played) Icons.Rounded.CheckCircle else Icons.Rounded.CheckCircleOutline,
                contentDescription =
                    stringResource(if (played) R.string.detail_mark_unwatched else R.string.detail_mark_watched),
            )
        }
    }
}

/**
 * Whether the viewer has watched this, in words: "Watched" for a film or a
 * finished series, "3 of 12 watched" for a series under way, nothing for one
 * not started.
 */
internal fun watchedLabel(state: DetailUiState): UiText? {
    val summary = state.summary
    return when {
        summary.played -> {
            uiText(R.string.detail_watched)
        }

        summary.watchedEpisodeCount > 0u && summary.episodeCount > 0u -> {
            UiText.Plural(
                R.plurals.detail_watched_progress,
                summary.watchedEpisodeCount.toInt(),
                listOf(summary.watchedEpisodeCount.toLong(), summary.episodeCount.toLong()),
            )
        }

        else -> {
            null
        }
    }
}

@Composable
private fun EpisodeRow(
    episode: EpisodeSummary,
    onPlay: () -> Unit,
    onToggleWatched: () -> Unit,
) {
    // An episode with no file is listed but not playable: the series has the
    // episode, this server does not have the file, and hiding it would make a
    // gap in the numbering that looks like a bug.
    val hasFile = episode.fileId != null

    ListItem(
        headlineContent = {
            Text(stringResource(R.string.detail_episode_heading, episode.episodeNumber.toLong(), episode.title))
        },
        supportingContent = {
            Text(
                text =
                    episode.description?.takeIf(String::isNotBlank)
                        ?: if (hasFile) "" else stringResource(R.string.detail_episode_unavailable),
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        },
        leadingContent = {
            Box(modifier = Modifier.width(BeamSizes.ThumbnailWidth / 2)) {
                Artwork(
                    url = episode.thumbnailUrl,
                    aspectRatio = BeamSizes.ThumbnailAspectRatio,
                )
            }
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                episode.durationSecs?.let { seconds ->
                    Text(Format.timecode(seconds))
                }
                // A tick that is also the toggle: watched episodes read at a
                // glance, and marking one is a single tap on the same spot.
                IconButton(onClick = onToggleWatched) {
                    Icon(
                        imageVector =
                            if (episode.played) Icons.Rounded.CheckCircle else Icons.Rounded.CheckCircleOutline,
                        contentDescription =
                            stringResource(
                                if (episode.played) {
                                    R.string.detail_mark_episode_unwatched
                                } else {
                                    R.string.detail_mark_episode_watched
                                },
                                episode.episodeNumber.toLong(),
                            ),
                        tint =
                            if (episode.played) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                    )
                }
            }
        },
        modifier =
            Modifier
                .fillMaxWidth()
                .then(if (hasFile) Modifier.remotePlace().clickable(onClick = onPlay) else Modifier),
    )
}
