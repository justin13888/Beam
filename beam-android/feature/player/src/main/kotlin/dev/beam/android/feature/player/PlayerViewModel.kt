package dev.beam.android.feature.player

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.asUiText
import dev.beam.android.core.ffi.network.NetworkAvailability
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.player.BeamPlayer
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.session.PlayerProvider
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.EpisodeSummary
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.SkipOffer
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.describePlaybackReport
import javax.inject.Inject

/** What the player screen shows, beyond the player's own state. */
public data class PlayerScreenState(
    /** The player's own state. */
    val playback: PlaybackUiState = PlaybackUiState(),
    /** Alternative files, for the quality switcher. */
    val sources: List<MediaSourceView> = emptyList(),
    /** The episode queued to play next, when there is one. */
    val upNext: EpisodeSummary? = null,
    /** Whether the up-next prompt is showing. */
    val isOfferingNext: Boolean = false,
    /** Whether the transport controls are visible. */
    val areControlsVisible: Boolean = true,
    /** Whether the viewer wants the next episode to start on its own. */
    val autoPlayNext: Boolean = true,
    /** The automatic switch to a smaller file that just happened, while it is on screen. */
    val downgrade: SourceDowngrade? = null,
    /**
     * Whether the viewer chose the file themselves, which turns the automatic
     * downgrade off: a viewer who picked the remux on purpose is not
     * overridden, however much it stalls.
     */
    val isSourcePinned: Boolean = false,
    /** Whether the playback settings sheet -- subtitles, audio, version, speed -- is open. */
    val isSettingsOpen: Boolean = false,
    /** Whether the stats are over the picture: not until asked for, and then until closed. */
    val isStatsOpen: Boolean = false,
    /**
     * Whether the screen is a picture-in-picture window. Nothing but the
     * picture is drawn then: the window is too small to touch, and the system
     * draws its own play and close controls over it.
     */
    val isInPictureInPicture: Boolean = false,
    /** The skip to offer a button for, while there is one. */
    val skip: SkipOffer? = null,
    /** What to open in another app, until it has been. */
    val elsewhere: ExternalPlayback? = null,
    /** Why it could not be, once it has been tried. */
    val elsewhereFailure: UiText? = null,
)

/**
 * A switch to a smaller file after sustained rebuffering.
 *
 * Always shown. Beam does not do adaptive bitrate (ADR-0014), and a silent
 * switch would be pretending to: the viewer is told what happened and can
 * take it back.
 */
public data class SourceDowngrade(
    /** What to tell the viewer, phrased by the core. */
    val message: UiText,
    /** The file playback left, so undoing the switch can return to it. */
    val fromFileId: String,
)

/**
 * The player screen.
 *
 * Owns nothing about decoding -- that is [BeamPlayer]'s job -- and exists to
 * decide what happens *around* playback: which file, what plays next, and when
 * to offer it.
 */
@HiltViewModel
public class PlayerViewModel
    @Inject
    constructor(
        private val player: BeamPlayer,
        private val playerProvider: PlayerProvider,
        private val playback: PlaybackRepository,
        private val catalog: CatalogRepository,
        preferences: PreferencesRepository,
        private val network: NetworkAvailability,
        savedStateHandle: SavedStateHandle,
    ) : ViewModel() {
        private val fileId: String =
            requireNotNull(savedStateHandle["fileId"]) {
                "the player needs a fileId"
            }
        private val mediaId: String? = savedStateHandle["mediaId"]

        /**
         * The episode playing, which moves on as the player advances through a
         * series: what plays after it, and which versions of it there are, are
         * asked about this episode and not the one the screen opened on.
         */
        private var episodeId: String? = savedStateHandle["episodeId"]

        private val mutableState = MutableStateFlow(PlayerScreenState())
        public val state: StateFlow<PlayerScreenState> = mutableState.asStateFlow()

        /** The file a downgrade was last attempted from, so one verdict asks once. */
        private var downgradeAttemptedFrom: String? = null

        private val skips = SkipFollower()

        private val following = NextEpisode(viewModelScope, player, playback, preferences, network)

        /** Whether the viewer turned the next episode down. */
        private var isNextDismissed = false

        /** Taken for metered until the platform says otherwise. */
        private var isMetered = true

        /**
         * What was playing when the next episode was asked for. It goes on
         * being what the player holds until that one is loaded, and its end
         * must not then move on a second time.
         */
        private var leaving: PlaybackRequest? = null

        /**
         * The instance the video surface renders from.
         *
         * Exposed rather than hidden behind [BeamPlayer] because a `PlayerView`
         * needs the real `Player` to attach a surface to; there is no way to
         * render video through an interface that does not name one. It is the same
         * singleton the media session publishes, so the notification and the
         * screen can never disagree about what is playing.
         */
        public val exoPlayer: androidx.media3.common.Player by lazy { playerProvider.exoPlayer() }

        init {
            viewModelScope.launch {
                val chosen = preferences.preferences.first()
                skips.setChoices(chosen.skips)
                mutableState.update { it.copy(autoPlayNext = chosen.autoPlayNext) }
            }
            viewModelScope.launch {
                player.state.collect { playbackState ->
                    val offer = skips.offer(playbackState)
                    mutableState.update {
                        it.copy(playback = playbackState, skip = offer?.takeUnless { found -> found.isAutomatic })
                    }
                    readyNext()
                    if (offer?.isAutomatic == true) seekPast(offer)
                    if (playbackState.hasEnded && playbackState.request !== leaving) onEnded()
                    if (playbackState.isRebufferingSustained) onSustainedRebuffering(playbackState)
                }
            }
            viewModelScope.launch {
                network.network.collect {
                    isMetered = it?.isMetered != false
                    readyNext()
                }
            }
            loadTitle()
        }

        private fun readyNext() {
            val current = mutableState.value
            // An episode that has ended, or been left, is moved on from, not prepared for.
            if (current.playback.hasEnded || current.playback.request === leaving) return
            following.follow(current.upNext, current.preloadFacts(isNextDismissed, isMetered))
        }

        /**
         * The versions of what is playing, for the switcher, and what plays
         * after it.
         *
         * Sources belong to a movie or an episode -- a show has none of its
         * own -- so an episode's are asked for by the episode. Up-next is the
         * server's answer for the episode playing now.
         */
        private fun loadTitle() {
            val episode = episodeId
            val titleId = episode ?: mediaId
            isNextDismissed = false
            mutableState.update { it.copy(sources = emptyList(), upNext = null) }
            viewModelScope.launch {
                titleId?.let { id ->
                    runCatching { playback.sources(id) }
                        .onSuccess { sources ->
                            // A later episode may have started while this one
                            // was asked about; its answer is not this one's.
                            if (episodeId == episode) mutableState.update { it.copy(sources = sources) }
                        }
                }
            }
            viewModelScope.launch {
                if (mediaId != null && episode != null) {
                    runCatching { catalog.upNext(mediaId, episode) }
                        .onSuccess { next ->
                            if (episodeId == episode) mutableState.update { it.copy(upNext = next) }
                        }
                }
            }
        }

        /**
         * Begin playback.
         *
         * A file the viewer picked before playback starts pinned, exactly as a
         * pick made in the player would. It only ever adds a pin: the route
         * calls this again when it is recomposed from scratch, such as after a
         * rotation, and that must not drop a pin set in the player since.
         */
        public fun start(request: PlaybackRequest) {
            mutableState.update { it.copy(isSourcePinned = it.isSourcePinned || request.isSourcePicked) }
            viewModelScope.launch { player.play(request) }
        }

        /** Toggle between playing and paused. */
        public fun togglePlayPause() {
            if (mutableState.value.playback.isPlaying) player.pause() else player.resume()
        }

        /** Play, whether or not it already is. */
        public fun resume(): Unit = player.resume()

        /** Try again after a failure, from where playback stopped. */
        public fun retry() {
            viewModelScope.launch { player.retry() }
        }

        /** How playback went, as text to copy to whoever runs the server; [client] is this app and its version. */
        public suspend fun report(client: String): String {
            val over = network.network.first()
            return describePlaybackReport(
                mutableState.value.report(
                    history = player.history(),
                    client = client,
                    linkBps = over?.let { playback.linkSpeed(it.id, mayMeasure = false) },
                    isMetered = over?.isMetered == true,
                ),
            )
        }

        /** Pause, whether or not it already is. */
        public fun pause(): Unit = player.pause()

        /** Seek to an absolute position. */
        public fun seekTo(positionMs: Long): Unit = player.seekTo(positionMs)

        /** Skip backwards by the standard interval. */
        public fun rewind(): Unit = player.seekBy(-SKIP_BACK_MS)

        /** Skip forwards by the standard interval. */
        public fun fastForward(): Unit = player.seekBy(SKIP_FORWARD_MS)

        /** Change playback speed. */
        public fun setSpeed(speed: Float): Unit = player.setSpeed(speed)

        /** Choose an audio track. */
        public fun selectAudioTrack(id: String): Unit = player.selectAudioTrack(id)

        /** Choose a subtitle track, or turn subtitles off. */
        public fun selectSubtitleTrack(id: String?): Unit = player.selectSubtitleTrack(id)

        /**
         * Switch to a different file, holding position.
         *
         * The viewer's own choice, so it pins the source: no automatic
         * downgrade overrides it afterwards.
         */
        public fun switchSource(source: MediaSourceView) {
            mutableState.update { it.copy(isSourcePinned = true, downgrade = null, isSettingsOpen = false) }
            viewModelScope.launch { player.switchSource(source.fileId, SwitchTrigger.MANUAL) }
        }

        /**
         * Take back an automatic downgrade: return to the file it left, and
         * pin it, since going back is the viewer saying they want that file.
         */
        public fun undoDowngrade() {
            val downgrade = mutableState.value.downgrade ?: return
            mutableState.update { it.copy(isSourcePinned = true, downgrade = null) }
            // The viewer asked for this file back: their choice, so manual.
            viewModelScope.launch { player.switchSource(downgrade.fromFileId, SwitchTrigger.MANUAL) }
        }

        /** Hide the downgrade notice, keeping the smaller file. */
        public fun dismissDowngrade() {
            mutableState.update { it.copy(downgrade = null) }
        }

        /** Show or hide the transport controls. */
        public fun setControlsVisible(visible: Boolean) {
            mutableState.update { it.copy(areControlsVisible = visible) }
        }

        /** Dismiss the up-next prompt without playing it. */
        public fun dismissUpNext() {
            isNextDismissed = true
            mutableState.update { it.copy(isOfferingNext = false) }
            readyNext()
        }

        /** Play the queued episode now. */
        public fun playNext() {
            val next = mutableState.value.upNext ?: return
            if (next.fileId == null) return
            // A different title: a pin on this episode's file says nothing about
            // which file of the next one the viewer wants.
            mutableState.update { it.copy(isOfferingNext = false, isSourcePinned = false, downgrade = null) }
            episodeId = next.id
            leaving = player.state.value.request
            downgradeAttemptedFrom = null
            // Asked again for the episode now playing, so the end of this one
            // advances to the one after it rather than replaying it.
            loadTitle()
            viewModelScope.launch {
                val nextFile = following.take(next)
                player.play(
                    PlaybackRequest(
                        mediaId = mediaId.orEmpty(),
                        episodeId = next.id,
                        fileId = nextFile,
                        title = next.title,
                        subtitle = uiText(R.string.player_episode_number, next.episodeNumber.toLong()),
                        artworkUrl = next.thumbnailUrl,
                        durationSecs = next.durationSecs,
                    ),
                )
            }
        }

        /** Take the skip on offer, into the next episode where nothing else follows. */
        public fun skip() {
            val current = mutableState.value
            val offer = current.skip ?: return
            // To the end first, so the server counts this one as watched.
            seekPast(offer)
            if (current.skipPlaysNext()) playNext()
        }

        /**
         * The end of [offer]'s span. One that all but reaches the end of the
         * file goes the whole way, so the next part or the end follows at once
         * and not after a few seconds of black.
         */
        private fun seekPast(offer: SkipOffer) {
            player.seekTo(if (offer.reachesEnd) player.state.value.durationMs else offer.endMs)
        }

        /** Go to the start of a chapter. */
        public fun seekToChapter(chapter: Chapter) {
            mutableState.update { it.copy(isSettingsOpen = false) }
            player.seekTo(chapter.startMs)
        }

        /**
         * Give another app what is playing, by a link that opens this file
         * alone and carries no session (ADR-0022). Playback here pauses: the
         * viewer has gone to watch it there.
         */
        public fun openElsewhere() {
            val playing = player.state.value
            val request = playing.request ?: return
            viewModelScope.launch {
                try {
                    val grant = playback.mediaGrant(playing.part?.fileId ?: request.fileId)
                    player.pause()
                    mutableState.update {
                        it.copy(
                            isSettingsOpen = false,
                            elsewhere = ExternalPlayback(grant.streamUrl, request.title, playing.positionMs),
                            elsewhereFailure = null,
                        )
                    }
                } catch (failure: BeamException) {
                    mutableState.update { it.copy(elsewhereFailure = failure.toFailure().message) }
                }
            }
        }

        /** The other app has been asked for. */
        public fun onOpenedElsewhere() {
            mutableState.update { it.copy(elsewhere = null) }
        }

        /** Open or close the playback settings sheet. */
        public fun setSettingsOpen(open: Boolean) {
            mutableState.update {
                it.copy(
                    isSettingsOpen = open,
                    areControlsVisible = it.areControlsVisible || open,
                    elsewhereFailure = null,
                )
            }
        }

        /** Show or hide the stats, and the picture they are over. */
        public fun setStatsOpen(open: Boolean) {
            mutableState.update { it.copy(isStatsOpen = open, isSettingsOpen = false) }
        }

        /** What this device measures of the file it plays, as of now. */
        public fun stats(): PlaybackStats? = player.stats()

        /**
         * The screen became, or stopped being, a picture-in-picture window.
         *
         * Entering hides every overlay; the settings sheet is closed rather
         * than left to reappear over the picture when the window grows back.
         */
        public fun setInPictureInPicture(inPictureInPicture: Boolean) {
            mutableState.update {
                it.copy(
                    isInPictureInPicture = inPictureInPicture,
                    isSettingsOpen = it.isSettingsOpen && !inPictureInPicture,
                )
            }
        }

        /**
         * The viewer closed the picture-in-picture window. Closing it is
         * stopping: playback would otherwise carry on with nothing on screen,
         * audible and out of reach but for the notification.
         */
        public fun onPictureInPictureDismissed() {
            player.pause()
        }

        /** Stop and release the decoder. */
        public fun stop(): Unit = player.stop()

        private fun onEnded() {
            val next = mutableState.value.upNext
            // Auto-advance only when there is somewhere to advance *to*. Offering
            // a prompt with nothing behind it, or auto-playing into an episode
            // whose file this server does not have, is worse than simply stopping.
            if (next?.fileId == null) return
            if (mutableState.value.autoPlayNext && !isNextDismissed) {
                playNext()
            } else {
                mutableState.update { it.copy(isOfferingNext = true) }
            }
        }

        private fun onSustainedRebuffering(playbackState: PlaybackUiState) {
            val request = playbackState.request ?: return
            if (mutableState.value.isSourcePinned) return
            if (downgradeAttemptedFrom == request.fileId) return
            downgradeAttemptedFrom = request.fileId
            // Sources belong to a movie or an episode; a show has none of its
            // own, so an episode is asked about by its own id.
            val titleId = request.episodeId ?: request.mediaId.takeIf { it.isNotEmpty() } ?: return
            viewModelScope.launch {
                val selection =
                    runCatching { playback.downgradeSource(titleId, request.fileId) }.getOrNull()
                        ?: return@launch
                // The viewer may have picked a file, or moved on, while the
                // core was asked: either way this answer is about a file that
                // is no longer the question.
                if (mutableState.value.isSourcePinned) return@launch
                if (player.state.value.request
                        ?.fileId != request.fileId
                ) {
                    return@launch
                }
                mutableState.update {
                    it.copy(
                        downgrade =
                            SourceDowngrade(message = selection.reason.asUiText(), fromFileId = request.fileId),
                    )
                }
                player.switchSource(selection.source.fileId, SwitchTrigger.AUTO)
            }
        }

        override fun onCleared() {
            // Deliberately not `release()`: the player is a singleton shared with
            // the media session, so releasing it here would kill background
            // playback the moment the screen went away.
            player.stop()
        }

        internal companion object {
            const val SKIP_BACK_MS = 10_000L
            const val SKIP_FORWARD_MS = 30_000L
        }
    }
