// Media3 marks most of its ExoPlayer, DataSource and offline surface
// @UnstableApi: the library guarantees behaviour, not source compatibility
// across minor versions. Opting in at the file level is what the library
// itself documents for application code; the protection is the pinned version
// in the catalog, and an upgrade is a deliberate change that recompiles here.
@file:UnstableApi

package dev.beam.android.core.media.player

import android.content.Context
import android.content.pm.PackageManager
import androidx.core.net.toUri
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.cache.Cache
import androidx.media3.exoplayer.ExoPlayer
import dev.beam.android.core.ffi.isAboutClientCertificate
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.TelemetryRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.R
import dev.beam.android.core.media.download.CompletedDownload
import dev.beam.android.core.media.download.CompletedDownloads
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.media.http.beamDataSourceFactory
import dev.beam.android.core.media.session.PlaybackSessionConnector
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.resolve
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.PartPosition
import uniffi.beam_client_core.PlaybackPart
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.RebufferMonitor
import uniffi.beam_client_core.RebufferMonitorInterface
import uniffi.beam_client_core.ServerHttpConfig
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.TelemetryClientKind
import uniffi.beam_client_core.partAbsoluteMs
import uniffi.beam_client_core.partLocate

/**
 * [BeamPlayer] over Media3's [ExoPlayer].
 *
 * Everything here runs on the main thread, because that is where the player's
 * `Looper` is; the suspending members only leave it to ask the core for a
 * playback configuration.
 */
internal class ExoBeamPlayer(
    private val context: Context,
    private val exoPlayer: ExoPlayer,
    private val repository: PlaybackRepository,
    telemetry: TelemetryRepository,
    private val clients: BeamHttpClientFactory,
    /** Where downloads land; every file is read from here first. */
    private val downloadCache: Cache,
    /** Which files are downloaded in full, so they play without asking the server. */
    private val completedDownloads: CompletedDownloads,
    private val scope: CoroutineScope,
    /** The media session: up from the moment something plays until [stop]. */
    private val sessions: PlaybackSessionConnector,
    /**
     * Whether rebuffering on this file is sustained. The rule is the core's;
     * this side only reports the stalls, timed on the player's own monotonic
     * clock, so a test player built with a fake clock drives it too.
     *
     * A parameter only so a JVM test can build the player without loading
     * the native core; production always takes the core's own monitor.
     */
    private val rebuffers: RebufferMonitorInterface = RebufferMonitor(),
) : BeamPlayer,
    Player.Listener {
    private val mutableState = MutableStateFlow(PlaybackUiState())
    override val state: StateFlow<PlaybackUiState> = mutableState.asStateFlow()

    private val reporter = ProgressReporter(repository, scope)

    /** Starts, start failures, rebuffers and switches, for the server's counts. */
    private val recorder = TelemetryRecorder(telemetry, scope)

    private val collector = PlaybackStatsCollector(exoPlayer)

    /** When the open stall began, on [nowMs]'s clock. */
    private var stallStartedAtMs: ULong = 0uL
    private var positionTicker: Job? = null

    /** The file playing: the source's own, or the part of it the player is in. */
    private var currentFileId: String? = null

    /**
     * The loaded source's parts, whose durations place them end to end, so a
     * switch holds position. The arithmetic is the core's.
     */
    private var loadedParts: List<PlaybackPart>? = null

    /**
     * True from a prepare or a seek until playback is next ready. Buffering
     * then is the player filling an empty buffer on purpose, not the
     * connection falling behind, and is never reported as a stall.
     */
    private var isFillingOnPurpose = false

    /** Whether a reported stall is still open. */
    private var isStalled = false

    /**
     * The part whose server-named start tracks have been applied, so they are
     * applied once per part: when its tracks first arrive, and never again
     * over a choice made since.
     */
    private var startTracksAppliedTo: String? = null

    /**
     * Whether the viewer has picked an audio or a subtitle track during this
     * title's playback. Their pick wins over what the server names for every
     * later part and source switch, until another title starts.
     */
    private var viewerPickedAudio = false
    private var viewerPickedSubtitle = false

    /**
     * The track selection the player was built with. A viewer's pick and the
     * start tracks applied for one title leave overrides, preferred languages
     * and a disabled subtitle type behind in the player's parameters; a new
     * title starts from these instead, so a title with no start tracks, or
     * none that match, gets the player's own choice and not the last title's.
     */
    private val baseTrackSelection = exoPlayer.trackSelectionParameters

    init {
        exoPlayer.addListener(this)
        // A television reports as one, so the operator's counts can tell a
        // living-room decoder from a phone's.
        val isTelevision = context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
        runCatching {
            telemetry.setClientKind(
                if (isTelevision) TelemetryClientKind.ANDROID_TV else TelemetryClientKind.ANDROID,
            )
        }
    }

    override fun stats(): PlaybackStats? = currentFileId?.let { collector.read() }

    override suspend fun play(request: PlaybackRequest) {
        // A new title starts on the tracks the server names for it.
        viewerPickedAudio = false
        viewerPickedSubtitle = false
        exoPlayer.trackSelectionParameters = baseTrackSelection
        // The resume position is within the file the request names, which for
        // a multi-part movie is the part the viewer was last in.
        val started =
            prepare(request) { plan ->
                PartPosition(
                    index = plan.startPartIndex,
                    offsetMs = (request.startPositionSecs * ProgressReporter.MILLIS_PER_SECOND).toLong(),
                )
            }
        if (started) {
            exoPlayer.playWhenReady = true
        }
    }

    override fun resume() {
        exoPlayer.playWhenReady = true
        // Dismissing the notification and a media stop key both stop the
        // player with its title still loaded, and a stopped player plays
        // nothing until it is prepared again. One stopped by an error stays
        // so: the screen offers a retry, which loads the title afresh. One
        // with nothing loaded is still waiting for its plan: prepared empty, it
        // would report the title ended, and the next episode would start.
        val isStoppedWithTitle = exoPlayer.playbackState == Player.STATE_IDLE && exoPlayer.mediaItemCount > 0
        if (isStoppedWithTitle && mutableState.value.error == null) {
            exoPlayer.prepare()
        }
    }

    override fun pause() {
        exoPlayer.playWhenReady = false
        // A paused viewer is not waiting on the network.
        endStall()
        recorder.flush()
    }

    override fun seekTo(positionMs: Long) {
        endStall()
        isFillingOnPurpose = true
        exoPlayer.seekTo(positionMs.coerceAtLeast(0L))
        refreshPosition()
        // Forced rather than left to the interval: a seek is the clearest
        // possible statement of where the viewer wants to be, and losing it
        // means resuming somewhere they explicitly left.
        forceReport()
    }

    override fun seekBy(deltaMs: Long) {
        val duration = exoPlayer.duration
        val target = (exoPlayer.currentPosition + deltaMs).coerceAtLeast(0L)
        seekTo(if (duration > 0L) target.coerceAtMost(duration) else target)
    }

    override fun setSpeed(speed: Float) {
        exoPlayer.setPlaybackSpeed(speed)
        mutableState.update { it.copy(speed = speed) }
    }

    override fun selectAudioTrack(id: String) {
        viewerPickedAudio = true
        applyOverride(C.TRACK_TYPE_AUDIO, id)
    }

    override fun selectSubtitleTrack(id: String?) {
        viewerPickedSubtitle = true
        if (id == null) {
            exoPlayer.trackSelectionParameters =
                exoPlayer.trackSelectionParameters
                    .buildUpon()
                    .clearOverridesOfType(C.TRACK_TYPE_TEXT)
                    .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                    .build()
            publishTracks(exoPlayer.currentTracks)
            return
        }
        exoPlayer.trackSelectionParameters =
            exoPlayer.trackSelectionParameters
                .buildUpon()
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
                .build()
        applyOverride(C.TRACK_TYPE_TEXT, id)
    }

    override suspend fun switchSource(
        fileId: String,
        trigger: SwitchTrigger,
    ) {
        val request = mutableState.value.request ?: return
        // From the part playing: once a multi-part source has moved on,
        // `request.fileId` still names the part it started in.
        recorder.switched(from = currentFileId ?: request.fileId, to = fileId, trigger = trigger)
        // Read the position before tearing anything down: after `prepare` the
        // player has been reset and `currentPosition` is zero, so reading it
        // afterwards would silently restart the title. Read as a moment of the
        // whole film, not of the part playing, so a switch between a
        // multi-part version and a whole file lands at the same scene.
        val resumeAtMs =
            loadedParts?.let { parts ->
                partAbsoluteMs(
                    parts,
                    exoPlayer.currentMediaItemIndex.coerceAtLeast(0).toUInt(),
                    exoPlayer.currentPosition,
                )
            } ?: exoPlayer.currentPosition
        val wasPlaying = exoPlayer.playWhenReady
        val switched =
            request.copy(
                fileId = fileId,
                startPositionSecs = resumeAtMs / ProgressReporter.MILLIS_PER_SECOND,
            )
        if (prepare(switched) { plan -> partLocate(plan.parts, resumeAtMs) }) {
            exoPlayer.playWhenReady = wasPlaying
        }
    }

    override fun stop() {
        reporter.stop()
        forceReport()
        positionTicker?.cancel()
        positionTicker = null
        exoPlayer.stop()
        exoPlayer.clearMediaItems()
        sessions.close()
        currentFileId = null
        loadedParts = null
        startTracksAppliedTo = null
        mutableState.value = PlaybackUiState()
        recorder.end()
    }

    override fun release() {
        reporter.stop()
        recorder.end()
        positionTicker?.cancel()
        positionTicker = null
        exoPlayer.removeListener(this)
        exoPlayer.removeAnalyticsListener(collector)
        sessions.close()
        exoPlayer.release()
        // The core's monitor holds a native handle; the interface does not
        // declare `close`, which UniFFI puts on the object itself.
        (rebuffers as? RebufferMonitor)?.close()
    }

    /**
     * Load the source [request] names, every part of it, and position the
     * player where [startAt] says within that plan.
     */
    private suspend fun prepare(
        request: PlaybackRequest,
        startAt: (PlaybackPlan) -> PartPosition,
    ): Boolean {
        // Sources belong to a movie or an episode; a show has none of its own,
        // so an episode's are asked for by the episode.
        val titleId = request.episodeId ?: request.mediaId.takeIf { it.isNotEmpty() }
        val plan =
            try {
                withDownloads(repository.playbackPlan(titleId, request.fileId))
            } catch (failure: BeamException) {
                // Signed out, the session expired, or no server: what is
                // downloaded in full still plays, from disk.
                downloadedPlan(request.fileId) ?: run {
                    mutableState.update {
                        it.copy(request = request, error = failure.toFailure().asPlaybackFailure())
                    }
                    return false
                }
            }
        if (plan.parts.isEmpty()) return false

        val factory =
            androidx.media3.exoplayer.source.DefaultMediaSourceFactory(
                beamDataSourceFactory(
                    context,
                    clients,
                    ServerHttpConfig(
                        baseUrl = plan.baseUrl,
                        headers = plan.headers,
                        trustedFingerprints = plan.trustedFingerprints,
                        host = plan.pinnedHost,
                        clientCertificateAlias = plan.clientCertificateAlias,
                        clientCertificateNeedsTls12 = plan.clientCertificateNeedsTls12,
                    ),
                    downloadCache,
                ),
            )
        // One item per part (issue #233): the player moves to the next as one
        // ends, and each is a direct play of its own file.
        val sources =
            plan.parts.mapIndexed { index, part ->
                factory.createMediaSource(mediaItem(request, part, index, plan.parts.size))
            }
        val start = startAt(plan)
        val startIndex = start.index.coerceAtMost(plan.parts.lastIndex.toUInt()).toInt()
        val startOffsetMs = start.offsetMs.coerceAtLeast(0L)
        val startPart = plan.parts[startIndex]

        // A different file: whatever the last one's stalls said about it, they
        // say nothing about this one.
        rebuffers.reset()
        if (startPart.fileId != currentFileId) collector.onFileChanged()
        // The part that plays first, not the file the request names: a switch
        // into a later part of a multi-part version names that version's
        // first file, and its first frame and stalls belong to `startPart`.
        recorder.begin(startPart.fileId)
        isStalled = false
        isFillingOnPurpose = true
        // Set before the items, so the transition the new playlist reports is
        // recognised as this start rather than a move to the next part.
        currentFileId = startPart.fileId
        loadedParts = plan.parts
        startTracksAppliedTo = null
        reporter.stop()
        exoPlayer.setMediaSources(sources, startIndex, startOffsetMs)
        exoPlayer.prepare()

        mutableState.value =
            PlaybackUiState(
                request = request,
                isBuffering = true,
                durationMs =
                    (startPart.durationSecs ?: request.durationSecs.takeIf { plan.parts.size == 1 })
                        ?.let { (it * ProgressReporter.MILLIS_PER_SECOND).toLong() }
                        ?: PlaybackUiState.UNKNOWN_DURATION,
                positionMs = startOffsetMs,
                partIndex = startIndex,
                partCount = plan.parts.size,
                parts = plan.parts,
            )
        followWithReports()
        startPositionTicker()
        return true
    }

    /**
     * The core's [plan], with each part downloaded in full played from its
     * download.
     *
     * Every part, sidecar subtitle and the start part stay the core's, so a
     * multi-part source whose first part alone is downloaded still plays its
     * later parts. A downloaded part plays from the URL its download was
     * fetched from, which is the key its bytes are cached under: the core's
     * URL for it names the active server, which after a server switch is not
     * the one the download came from. Offline, the core plans the download
     * from its record, whose parts and subtitle files are already named by
     * those URLs, so all of it plays from disk.
     */
    private suspend fun withDownloads(plan: PlaybackPlan): PlaybackPlan =
        plan.copy(
            parts =
                plan.parts.map { part ->
                    completedDownloads.completed(part.fileId)?.let { download -> part.copy(url = download.uri) } ?: part
                },
        )

    /**
     * The plan for a file downloaded in full, for when the core cannot plan it
     * from a server; null when the file is not downloaded.
     *
     * The core's plan needs a session and a server, and a download is played
     * exactly when there may be neither -- after the session has expired, or
     * signed out. Its record still names every part and subtitle file, so all
     * of it plays. While a part of it is not here, what is played is the one
     * file asked for: its other parts could not be fetched.
     */
    private suspend fun downloadedPlan(fileId: String): PlaybackPlan? {
        val download = completedDownloads.completed(fileId) ?: return null
        return completeDownloadPlan(fileId) ?: fileAlone(download)
    }

    /**
     * The core's plan of the download holding [fileId], where every part of
     * it is downloaded; null otherwise. A subtitle file that is not
     * downloaded is left out, since there is nothing to fetch it with.
     */
    private suspend fun completeDownloadPlan(fileId: String): PlaybackPlan? {
        val plan =
            try {
                repository.downloadedPlaybackPlan(fileId)
            } catch (_: BeamException) {
                // The records cannot be read; the file itself still can.
                null
            } ?: return null
        val parts =
            plan.parts.map { part ->
                val download = completedDownloads.completed(part.fileId) ?: return null
                part.copy(
                    url = download.uri,
                    sidecarSubtitles =
                        part.sidecarSubtitles.filter { sidecar ->
                            sidecar.sidecarId?.let { completedDownloads.completed(it) } != null
                        },
                )
            }
        return plan.copy(parts = parts)
    }

    /**
     * [download] as a plan of one part. It plays from the URL the download was
     * fetched from, which is the key its bytes are cached under. No session
     * goes with it: every byte is on disk, and the server is never asked for
     * one.
     */
    private fun fileAlone(download: CompletedDownload): PlaybackPlan =
        PlaybackPlan(
            parts =
                listOf(
                    PlaybackPart(
                        fileId = download.fileId,
                        url = download.uri,
                        durationSecs = null,
                        sidecarSubtitles = emptyList(),
                    ),
                ),
            startPartIndex = 0u,
            headers = emptyMap(),
            trustedFingerprints = emptyList(),
            pinnedHost = "",
            baseUrl = "",
        )

    private fun mediaItem(
        request: PlaybackRequest,
        part: PlaybackPart,
        index: Int,
        count: Int,
    ): MediaItem {
        // The lock screen says which part is playing, so "Part 2 of 2" is not
        // mistaken for the film restarting.
        val requested = request.subtitle?.resolve(context.resources)
        val subtitle =
            if (count > 1) {
                listOfNotNull(
                    requested,
                    context.getString(R.string.media_part_of, index + 1, count),
                ).joinMetadata(context.resources)
            } else {
                requested
            }
        return MediaItem
            .Builder()
            .setUri(part.url)
            .setMediaId(part.fileId)
            .setSubtitleConfigurations(
                part.sidecarSubtitles.mapNotNull { sidecarSubtitle(it, context.resources) }.map { sidecar ->
                    MediaItem.SubtitleConfiguration
                        .Builder(sidecar.url.toUri())
                        .setId(sidecar.id)
                        .setMimeType(sidecar.mimeType)
                        .setLanguage(sidecar.language)
                        .setLabel(sidecar.label)
                        .setSelectionFlags(sidecar.selectionFlags)
                        .setRoleFlags(sidecar.roleFlags)
                        .build()
                },
            ).setMediaMetadata(
                MediaMetadata
                    .Builder()
                    .setTitle(request.title)
                    .setSubtitle(subtitle)
                    .setArtworkUri(request.artworkUrl?.let(android.net.Uri::parse))
                    .build(),
            ).build()
    }

    private fun applyOverride(
        trackType: Int,
        id: String,
    ) {
        val tracks = exoPlayer.currentTracks
        val group =
            tracks.groups.firstOrNull { candidate ->
                candidate.type == trackType &&
                    (0 until candidate.length).any { index ->
                        trackId(candidate, index) == id
                    }
            } ?: return
        val index = (0 until group.length).first { trackId(group, it) == id }
        // The override names this file's track group, which the next part or
        // source does not have; its language is what carries the viewer's
        // pick over to them.
        val language = group.getTrackFormat(index).language

        exoPlayer.trackSelectionParameters =
            exoPlayer.trackSelectionParameters
                .buildUpon()
                .setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, index))
                .apply {
                    if (trackType == C.TRACK_TYPE_AUDIO) {
                        setPreferredAudioLanguage(language)
                    } else {
                        setPreferredTextLanguage(language)
                    }
                }.build()
        publishTracks(exoPlayer.currentTracks)
    }

    /**
     * Start the part playing on the tracks the server named for the viewer,
     * once, as its tracks first arrive. A type the viewer has picked a track
     * of in this title is left as they picked it.
     */
    private fun applyStartTracks(tracks: Tracks) {
        if (tracks.isEmpty) return
        val part = loadedParts?.getOrNull(exoPlayer.currentMediaItemIndex) ?: return
        if (startTracksAppliedTo == part.fileId) return
        startTracksAppliedTo = part.fileId
        val start = part.startTracks ?: return

        val parameters = exoPlayer.trackSelectionParameters.buildUpon()
        if (!viewerPickedAudio) {
            val audio = tracks.startAudio(start)
            if (audio is StartChoice.Select) {
                parameters.setOverrideForType(TrackSelectionOverride(audio.group.mediaTrackGroup, audio.index))
            }
        }
        if (!viewerPickedSubtitle) {
            when (val subtitle = tracks.startSubtitle(start)) {
                StartChoice.Keep -> {
                    Unit
                }

                StartChoice.Off -> {
                    parameters.clearOverridesOfType(C.TRACK_TYPE_TEXT).setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                }

                is StartChoice.Select -> {
                    parameters
                        .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
                        .setOverrideForType(TrackSelectionOverride(subtitle.group.mediaTrackGroup, subtitle.index))
                }
            }
        }
        exoPlayer.trackSelectionParameters = parameters.build()
    }

    private fun startPositionTicker() {
        positionTicker?.cancel()
        positionTicker =
            scope.launch {
                while (isActive) {
                    refreshPosition()
                    // Belt and braces for a seek the player satisfied without
                    // ever leaving READY: the flag must not outlive the fill it
                    // was set for, or every later stall would go unreported.
                    if (exoPlayer.playbackState == Player.STATE_READY) isFillingOnPurpose = false
                    // A stall that never ends produces no further player
                    // events, and it is the one that most needs to trip.
                    if (isStalled) publishRebuffering(rebuffers.poll(nowMs()))
                    delay(POSITION_POLL_MS)
                }
            }
    }

    private fun refreshPosition() {
        mutableState.update {
            it.copy(
                positionMs = exoPlayer.currentPosition.coerceAtLeast(0L),
                bufferedPositionMs = exoPlayer.bufferedPosition.coerceAtLeast(0L),
                durationMs =
                    exoPlayer.duration.takeIf { value -> value != C.TIME_UNSET }
                        ?: it.durationMs,
            )
        }
    }

    private fun sample(): PlaybackPosition? {
        val fileId = currentFileId ?: return null
        if (fileId.isEmpty()) return null
        return PlaybackPosition(
            positionMs = exoPlayer.currentPosition.coerceAtLeast(0L),
            durationMs = exoPlayer.duration.takeIf { it != C.TIME_UNSET },
        )
    }

    private fun nowMs(): ULong = exoPlayer.clock.elapsedRealtime().toULong()

    private fun startStall() {
        if (isStalled || isFillingOnPurpose || !exoPlayer.playWhenReady) return
        isStalled = true
        stallStartedAtMs = nowMs()
        publishRebuffering(rebuffers.stallStarted(stallStartedAtMs))
    }

    private fun endStall() {
        if (!isStalled) return
        isStalled = false
        val endedAtMs = nowMs()
        val durationMs = if (endedAtMs > stallStartedAtMs) (endedAtMs - stallStartedAtMs).toLong() else 0L
        recorder.stalled(durationMs = durationMs)
        collector.onStalled(durationMs)
        publishRebuffering(rebuffers.stallEnded(endedAtMs))
    }

    /**
     * Which of the file's audio tracks is playing, counted the way the server
     * lists the file's `audio_tracks`: the selected one's position among the
     * audio groups, which ExoPlayer exposes one per stream in container order,
     * the order probing records them in. Null before any is selected.
     */
    private fun selectedAudioTrackIndex(): UInt? =
        exoPlayer.currentTracks.groups
            .filter { it.type == C.TRACK_TYPE_AUDIO }
            .indexOfFirst { it.isSelected }
            .takeIf { it >= 0 }
            ?.toUInt()

    private fun publishRebuffering(sustained: Boolean) {
        if (sustained && !mutableState.value.isRebufferingSustained) {
            mutableState.update { it.copy(isRebufferingSustained = true) }
        }
    }

    private fun forceReport() {
        val fileId = currentFileId ?: return
        val sample = sample() ?: return
        reporter.forceReport(fileId, sample)
    }

    /**
     * Report progress exactly while the title plays or fills its buffer, and
     * force the position out the moment that ends.
     *
     * Read from the player rather than from [resume] and [pause], because the
     * media session (notification, headset, audio focus) plays, pauses and
     * stops the player without going through either.
     */
    private fun followWithReports() {
        val state = exoPlayer.playbackState
        val isUnderWay =
            exoPlayer.playWhenReady && (state == Player.STATE_BUFFERING || state == Player.STATE_READY)
        if (isUnderWay == reporter.isRunning) return
        if (isUnderWay) {
            currentFileId?.let { reporter.start(it, ::sample) }
        } else {
            reporter.stop()
            forceReport()
        }
    }

    // --- Player.Listener -------------------------------------------------

    override fun onIsPlayingChanged(isPlaying: Boolean) {
        // Here rather than in play() and resume(), so every way playback can
        // begin brings the session up, and a title that never plays shows no
        // controls for it.
        if (isPlaying) sessions.open()
        mutableState.update { it.copy(isPlaying = isPlaying) }
    }

    override fun onPlayWhenReadyChanged(
        playWhenReady: Boolean,
        reason: Int,
    ) {
        // The media session (notification, headset, audio focus) flips
        // playWhenReady on the player directly, bypassing pause() and
        // resume(), so the stall follows the flag here rather than there.
        if (!playWhenReady) {
            endStall()
        } else if (exoPlayer.playbackState == Player.STATE_BUFFERING) {
            startStall()
        }
        followWithReports()
    }

    override fun onPlaybackStateChanged(playbackState: Int) {
        mutableState.update {
            it.copy(
                isBuffering = playbackState == Player.STATE_BUFFERING,
                hasEnded = playbackState == Player.STATE_ENDED,
            )
        }
        when (playbackState) {
            Player.STATE_BUFFERING -> {
                startStall()
            }

            Player.STATE_READY -> {
                isFillingOnPurpose = false
                endStall()
            }

            Player.STATE_IDLE -> {
                // Whoever prepares it next, that buffering is the first fill.
                isFillingOnPurpose = true
                endStall()
            }

            else -> {
                endStall()
            }
        }
        if (playbackState == Player.STATE_READY) {
            refreshPosition()
        }
        // A finished title is reported at its real position rather than its
        // duration: the server decides what counts as watched, and rounding
        // up here would take that decision away from it.
        followWithReports()
    }

    override fun onTracksChanged(tracks: Tracks) {
        applyStartTracks(tracks)
        publishTracks(tracks)
    }

    override fun onMediaItemTransition(
        mediaItem: MediaItem?,
        reason: Int,
    ) {
        val fileId = mediaItem?.mediaId ?: return
        if (fileId == currentFileId || currentFileId == null) return
        // The next part of the same source. Nothing is reported for the part
        // that ended -- only the last part can mark the title played, and that
        // is the server's call -- and from here progress is the new part's, at
        // the position within it, which is what the server records.
        reporter.stop()
        currentFileId = fileId
        recorder.partChanged(fileId)
        rebuffers.reset()
        collector.onFileChanged()
        isStalled = false
        val index = exoPlayer.currentMediaItemIndex
        // The subtitle files listed are the part's own, and one that cannot be
        // drawn is no track the player would announce a change of.
        publishTracks(exoPlayer.currentTracks)
        mutableState.update {
            it.copy(
                partIndex = index,
                positionMs = 0L,
                durationMs = PlaybackUiState.UNKNOWN_DURATION,
                isRebufferingSustained = false,
            )
        }
        followWithReports()
    }

    override fun onRenderedFirstFrame() {
        recorder.firstFrame(selectedAudioTrackIndex())
    }

    override fun onPlayerError(error: PlaybackException) {
        recorder.failed(
            isNetwork = error.errorCode in NETWORK_ERRORS,
            audioTrackIndex = selectedAudioTrackIndex(),
        )
        reporter.stop()
        forceReport()
        val failure = error.asPlaybackFailure()
        mutableState.update { it.copy(error = failure, isBuffering = false) }
        if (failure.requiresSignIn) {
            confirmSessionWithCore(failure)
        } else if (error.isFromTheConnection()) {
            askCoreAboutClientCertificate(failure)
        }
    }

    /**
     * Let the core say whether the stream failed over the client certificate.
     *
     * Media3 sees a server that would not have the device's certificate as a
     * lost connection or a bare refusal. The core reads the same refusal for
     * what it is, so one call to the server through it settles which this
     * was. Any other answer leaves [failure] as Media3 told it.
     */
    private fun askCoreAboutClientCertificate(failure: PlaybackFailure) {
        scope.launch {
            try {
                repository.probeActiveServer()
            } catch (refusal: BeamException) {
                if (!refusal.isAboutClientCertificate()) return@launch
                mutableState.update { state ->
                    if (state.error === failure) state.copy(error = refusal.toFailure().asPlaybackFailure()) else state
                }
            }
        }
    }

    /**
     * Let the core see the refusal the player just got.
     *
     * The stream is fetched by Media3's own connection, so a `401` on it never
     * reaches the core's session machine, which is what tells the app to send
     * the viewer to sign in. One secured call through the core puts the same
     * cookie in front of the server: if the server refuses it there too, the
     * core moves the session to `Expired` and announces it, exactly as for any
     * API call. The core decides, not this class -- a stray `401` from a proxy
     * in front of the stream does not sign anyone out while the server still
     * honours the session. The cheapest secured call the repository offers is
     * one row of "continue watching"; its answer is only the side effect.
     *
     * Where the core does not confirm the expiry, [failure] stops claiming
     * one: nothing would send the viewer to sign in, so a sign-in prompt with
     * no retry would leave them stuck. It becomes the retryable refusal it
     * was before the status was read.
     */
    private fun confirmSessionWithCore(failure: PlaybackFailure) {
        scope.launch {
            val confirmed =
                try {
                    repository.continueWatching(SESSION_PROBE_LIMIT)
                    false
                } catch (probeFailure: BeamException) {
                    // The expiry, if that is what this was, is already announced.
                    probeFailure.toFailure().requiresSignIn
                }
            if (!confirmed) {
                mutableState.update { state ->
                    // Only the failure this probe was for: a newer one, or a
                    // new file, is not this probe's to rewrite.
                    if (state.error === failure) state.copy(error = streamRefusedWithSessionHonoured()) else state
                }
            }
        }
    }

    private fun publishTracks(tracks: Tracks) {
        val sidecars = loadedParts?.getOrNull(exoPlayer.currentMediaItemIndex)?.sidecarSubtitles.orEmpty()
        mutableState.update {
            it.copy(
                audioTracks = tracks.optionsOfType(C.TRACK_TYPE_AUDIO, context.resources),
                subtitleTracks =
                    tracks.optionsOfType(C.TRACK_TYPE_TEXT, context.resources) +
                        sidecars.unsupportedOptions(context.resources),
            )
        }
    }

    internal companion object {
        /**
         * Fast enough that the scrubber does not visibly step, slow enough not
         * to recompose the player chrome on every frame.
         */
        const val POSITION_POLL_MS: Long = 500L

        /** One row: the call is asked for its session check, not its answer. */
        const val SESSION_PROBE_LIMIT: UInt = 1u
    }
}
