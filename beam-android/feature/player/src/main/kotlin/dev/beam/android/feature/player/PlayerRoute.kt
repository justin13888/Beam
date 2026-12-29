package dev.beam.android.feature.player

import android.app.Activity
import android.content.Intent
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfo
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.cast.MediaRouteButton
import androidx.media3.cast.rememberMediaRouteButtonState
import androidx.media3.common.util.UnstableApi
import dev.beam.android.core.designsystem.BeamVideoColors
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.model.PlaybackRequest
import kotlinx.coroutines.delay

/** The player, wired to its view model. */
@OptIn(UnstableApi::class)
@Composable
public fun PlayerRoute(
    request: PlaybackRequest,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    viewModel: PlayerViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val activity = LocalActivity.current
    val context = LocalContext.current

    LaunchedEffect(request.fileId) {
        viewModel.start(request)
    }

    // The screen must not dim during a film. Held only while this screen is
    // composed and while something is actually playing on it, so neither a
    // paused player nor a television keeps the display awake indefinitely.
    val isPlayingHere = state.playback.isPlaying && state.playback.castingTo == null
    DisposableEffect(activity, isPlayingHere) {
        val window = (activity as? Activity)?.window
        if (isPlayingHere) {
            window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    // Where the picture sits on screen, for the shrink into a window to start from.
    var videoBounds by remember { mutableStateOf<android.graphics.Rect?>(null) }
    val isTelevision = LocalIsTelevision.current
    // Not on a television, where leaving the app pauses: a film in a window is
    // still on screen, so nothing would stop it.
    if (!isTelevision) {
        PictureInPicture(
            isPlaying = isPlayingHere,
            sourceRectHint = videoBounds,
            onModeChanged = viewModel::setInPictureInPicture,
            onDismissed = viewModel::onPictureInPictureDismissed,
        )
    }

    val focus = remember { PlayerFocus() }
    val copy = rememberCopier(R.string.player_copy_report, R.string.player_report_copied)

    // Controls fade out on their own while playing, and stay put while paused
    // -- a viewer who paused is usually looking at the frame, not waiting for
    // the chrome to disappear. Never while the settings sheet or the list of
    // televisions is open over them, and on a television not while the remote is
    // moving among them.
    // Media3's own button, which it marks @UnstableApi like the player.
    val castButton = rememberMediaRouteButtonState()
    val isDialogOpen = state.isSettingsOpen || castButton.isPickerVisible
    LaunchedEffect(state.areControlsVisible, state.playback.isPlaying, isDialogOpen, focus.presses) {
        if (state.areControlsVisible && state.playback.isPlaying && !isDialogOpen) {
            delay(CONTROLS_TIMEOUT_MS)
            viewModel.setControlsVisible(false)
        }
    }

    // The downgrade notice stays long enough to read and to reach "Undo", then
    // gets out of the picture; the smaller file keeps playing either way.
    LaunchedEffect(state.downgrade) {
        if (state.downgrade != null) {
            delay(DOWNGRADE_NOTICE_TIMEOUT_MS)
            viewModel.dismissDowngrade()
        }
    }

    // Read from the window on every change, so folding a device half-open
    // mid-film moves the controls below the fold without restarting anything:
    // the activity handles its own configuration changes, and the player and
    // its position live in the view model.
    val posture = playerPostureOf(currentWindowAdaptiveInfo().windowPosture)

    PlayerFrame(
        posture = posture,
        modifier =
            modifier
                .fillMaxSize()
                .background(BeamVideoColors.Backdrop)
                .pointerInput(Unit) {
                    detectTapGestures(
                        onTap = { viewModel.setControlsVisible(!state.areControlsVisible) },
                    )
                }.then(if (isTelevision) Modifier.playerRemote(state, focus, viewModel) else Modifier),
        video = { videoModifier ->
            VideoSurface(
                player = viewModel.exoPlayer,
                modifier =
                    videoModifier
                        .onGloballyPositioned { coordinates ->
                            val bounds = coordinates.boundsInWindow()
                            videoBounds =
                                android.graphics.Rect(
                                    bounds.left.toInt(),
                                    bounds.top.toInt(),
                                    bounds.right.toInt(),
                                    bounds.bottom.toInt(),
                                )
                        },
            )
        },
        controls = { controlsModifier ->
            PlayerControls(
                state = state,
                onTogglePlayPause = viewModel::togglePlayPause,
                onSeek = viewModel::seekTo,
                onRewind = viewModel::rewind,
                onFastForward = viewModel::fastForward,
                onOpenSettings = { viewModel.setSettingsOpen(true) },
                onClose = {
                    viewModel.stop()
                    onClose()
                },
                onPlayNext = viewModel::playNext,
                onDismissNext = viewModel::dismissUpNext,
                onUndoDowngrade = viewModel::undoDowngrade,
                modifier = controlsModifier,
                posture = posture,
                focus = focus,
                onSkip = viewModel::skip,
                castButton = { if (!isTelevision) MediaRouteButton(state = castButton) },
                readStats = viewModel::stats,
                onCloseStats = { viewModel.setStatsOpen(false) },
                onRetry = viewModel::retry,
                onCopyReport = { copy { viewModel.report(context.describeClient()) } },
            )
        },
    )

    LaunchedEffect(state.elsewhere) {
        val elsewhere = state.elsewhere ?: return@LaunchedEffect
        context.startActivity(Intent.createChooser(elsewhere.intent(), null))
        viewModel.onOpenedElsewhere()
    }

    if (state.isSettingsOpen && !state.isInPictureInPicture) {
        PlayerSettingsSheet(
            playback = state.playback,
            sources = state.sources,
            onSubtitle = viewModel::selectSubtitleTrack,
            onAudio = viewModel::selectAudioTrack,
            onSource = viewModel::switchSource,
            onSpeed = viewModel::setSpeed,
            onChapter = viewModel::seekToChapter,
            // The television has it already.
            onOpenElsewhere = (viewModel::openElsewhere).takeIf { state.playback.castingTo == null },
            elsewhereFailure = state.elsewhereFailure,
            isStatsOpen = state.isStatsOpen,
            onStats = viewModel::setStatsOpen,
            onDismiss = { viewModel.setSettingsOpen(false) },
        )
    }
}

private const val CONTROLS_TIMEOUT_MS = 3_500L

private const val DOWNGRADE_NOTICE_TIMEOUT_MS = 8_000L
