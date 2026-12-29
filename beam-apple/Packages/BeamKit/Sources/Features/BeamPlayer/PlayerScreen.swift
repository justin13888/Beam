import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamPlayback
import BeamUI
import SwiftUI

/// The fullscreen player.
///
/// The controls are Beam's rather than the system's even when `AVPlayerEngine`
/// is driving, so the transport looks and behaves the same whichever engine is
/// underneath -- a viewer should not be able to tell which container they
/// picked. The system chrome is still there underneath for Picture in Picture
/// and AirPlay, which `SampleBufferEngine` cannot offer.
public struct PlayerScreen: View {
    @State private var model: PlayerModel
    /// Where the scrubber is being dragged, until it is let go.
    @State private var scrubbedTo: Double?
    @State private var hasCopiedReport = false
    @Environment(\.scenePhase) private var scenePhase
    private let onClose: () -> Void
    private let onFinished: () -> Void
    private let onPlayNext: (EpisodeSummary, _ isStatsOpen: Bool) -> Void

    /// Build the screen.
    ///
    /// - Parameter onFinished: called once playback has stopped and said where.
    /// - Parameter onPlayNext: called with the episode to play, and whether the
    ///   stats are open, which they then stay.
    public init(
        model: PlayerModel,
        onClose: @escaping () -> Void,
        onFinished: @escaping () -> Void,
        onPlayNext: @escaping (EpisodeSummary, _ isStatsOpen: Bool) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.onClose = onClose
        self.onFinished = onFinished
        self.onPlayNext = onPlayNext
    }

    public var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()

            if let surface = model.surface {
                // A version in another container can need the other engine,
                // whose picture is another view.
                surface.view.id(surface.id)
            }

            if let text = model.snapshot.activeSubtitleText {
                subtitleOverlay(text)
            }

            // Under the controls, so that they stay in reach on a small screen.
            if model.isStatsOpen {
                StatsPanel(model: model)
            }

            if case .failed(let reason) = model.snapshot.status {
                failure(reason.message)
            } else if model.areControlsVisible {
                controls
            }

            if let message = model.waitMessage {
                waitBanner(message)
            }

            if model.shouldOfferUpNext, let next = model.nextEpisode {
                upNextCard(next)
            }

            // The card says the same, and more, once it is up.
            if let offer = model.skipOffer, !(model.skipPlaysNext && model.shouldOfferUpNext) {
                skipButton(offer)
            }

            if let notice = model.notice {
                noticeBanner(notice)
            }
        }
        .sheet(item: $model.elsewhere) { elsewhere in
            elsewhereSheet(elsewhere.url)
        }
        .task { await model.start() }
        .onDisappear {
            Task {
                await model.stop()
                onFinished()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background { model.enteredBackground() }
        }
        #if os(iOS)
        .statusBarHidden(!model.areControlsVisible)
        .persistentSystemOverlays(model.areControlsVisible ? .automatic : .hidden)
        #endif
        .onTapGesture {
            withAnimation(.smooth) { model.areControlsVisible.toggle() }
        }
    }

    private var controls: some View {
        VStack {
            HStack {
                Button {
                    onClose()
                } label: {
                    Label("Close", systemImage: "xmark")
                        .labelStyle(.iconOnly)
                }
                .buttonStyle(.glass)

                VStack(alignment: .leading, spacing: 0) {
                    Text(model.request.title).font(.headline).lineLimit(1)
                    if let subtitle = model.request.subtitle {
                        Text(subtitle)
                            .font(.caption)
                            .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
                            .lineLimit(1)
                    }
                    if let part = model.partLabel {
                        Text(part)
                            .font(.caption)
                            .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
                    }
                }
                Spacer()
                if model.snapshot.status.isWaiting {
                    ProgressView()
                }
                #if os(iOS)
                if model.engineKind == .avPlayer {
                    AirPlayButton()
                        .frame(width: 44, height: 44)
                        .accessibilityLabel("AirPlay")
                }
                #endif
                trackMenu
            }
            .padding(BeamTheme.Spacing.regular)

            Spacer()

            BeamGlassGroup {
                VStack(spacing: BeamTheme.Spacing.compact) {
                    scrubber
                    transport
                }
                .beamGlassPadding()
            }
            .padding(BeamTheme.Spacing.regular)
        }
        .transition(.opacity)
    }

    private var scrubber: some View {
        VStack(spacing: BeamTheme.Spacing.tight) {
            if scrubbedTo != nil {
                scrubPreview
            }
            Slider(
                value: Binding(
                    get: { shownPosition },
                    set: {
                        scrubbedTo = $0
                        model.preview(at: $0)
                    }
                ),
                in: 0...max(model.snapshot.duration ?? 1, 1),
                // Only where it is let go: every moment on the way would be a
                // seek of its own, and in a film in parts a file of its own.
                onEditingChanged: { isScrubbing in
                    if !isScrubbing, let target = scrubbedTo {
                        model.seek(to: target)
                        scrubbedTo = nil
                        model.preview(at: nil)
                    }
                }
            )
            .disabled(!model.snapshot.isSeekable)
            .overlay { chapterMarks }

            HStack {
                Text(BeamFormat.timecode(seconds: shownPosition))
                Spacer()
                if let chapter = model.chapter(at: shownPosition) {
                    Text(chapter.title).lineLimit(1)
                    Spacer()
                }
                if let duration = model.snapshot.duration {
                    Text(
                        "-\(BeamFormat.timecode(seconds: max(0, duration - shownPosition)))"
                    )
                }
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
        }
    }

    /// The moment being looked for: its picture, where the server has made
    /// them, and its time either way.
    private var scrubPreview: some View {
        VStack(spacing: BeamTheme.Spacing.tight) {
            if let picture = model.previews.picture {
                Image(decorative: picture, scale: 1)
                    .resizable()
                    .scaledToFit()
                    .frame(height: 120)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
            }
            Text(BeamFormat.timecode(seconds: shownPosition))
                .font(.headline.monospacedDigit())
        }
        .accessibilityHidden(true)
    }

    /// Where each chapter but the first begins, on the seek bar.
    private var chapterMarks: some View {
        GeometryReader { bar in
            let duration = model.snapshot.duration ?? 0
            ForEach(model.chapters.filter { $0.start > 0 && $0.start < duration }) { chapter in
                Capsule()
                    .fill(.white)
                    .frame(width: 2, height: 10)
                    .position(
                        x: bar.size.width * (chapter.start / duration),
                        y: bar.size.height / 2
                    )
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func skipButton(_ offer: SkipOffer) -> some View {
        VStack {
            Spacer()
            HStack {
                Spacer()
                Button(skipLabel(offer)) {
                    Task {
                        if let next = await model.skipAhead() {
                            onPlayNext(next, model.isStatsOpen)
                        }
                    }
                }
                .buttonStyle(.glassProminent)
                .keyboardShortcut("s", modifiers: [])
            }
            .padding(BeamTheme.Spacing.loose)
            // Above the seek bar while that shows.
            .padding(.bottom, model.areControlsVisible ? 160 : 0)
        }
    }

    private func skipLabel(_ offer: SkipOffer) -> String {
        if model.skipPlaysNext { return "Next episode" }
        return switch offer.kind {
        case .recap: "Skip recap"
        case .intro: "Skip intro"
        case .credits: "Skip credits"
        case .preview: "Skip preview"
        }
    }

    /// Hands the link over, and says what it is worth: whoever has it can
    /// fetch the file while it lasts.
    private func elsewhereSheet(_ url: URL) -> some View {
        VStack(spacing: BeamTheme.Spacing.regular) {
            Text("Open in another player").font(.headline)
            Text(
                """
                This link plays the file for four hours without signing in, so \
                share it only with a player you use. Beam cannot follow where \
                another player gets to.
                """
            )
            .font(.callout)
            .multilineTextAlignment(.center)
            ShareLink(item: url)
                .buttonStyle(.glassProminent)
            Button("Done") { model.elsewhere = nil }
                .buttonStyle(.glass)
        }
        .padding(BeamTheme.Spacing.loose)
        .presentationDetents([.medium])
    }

    private var transport: some View {
        HStack(spacing: BeamTheme.Spacing.loose) {
            Button {
                model.skip(by: -NowPlayingCenter.skipInterval)
            } label: {
                Image(systemName: "gobackward.15")
            }
            .buttonStyle(.glass)

            Button {
                model.togglePlayPause()
            } label: {
                Image(systemName: model.isPlaying ? "pause.fill" : "play.fill")
                    .font(.title)
            }
            .buttonStyle(.glassProminent)

            Button {
                model.skip(by: NowPlayingCenter.skipInterval)
            } label: {
                Image(systemName: "goforward.15")
            }
            .buttonStyle(.glass)
        }
    }

    private var trackMenu: some View {
        Menu {
            if !model.snapshot.audioTracks.isEmpty {
                Section("Audio") {
                    ForEach(model.snapshot.audioTracks) { track in
                        Button {
                            model.selectAudioTrack(id: track.id)
                        } label: {
                            Label(
                                track.label,
                                systemImage: track.id == model.snapshot.selectedAudioTrackID
                                    ? "checkmark" : ""
                            )
                        }
                        // A track with no decoder on this device stays visible
                        // and disabled: hiding it would look like the file did
                        // not have it.
                        .disabled(!track.isPlayable)
                    }
                }
            }
            Section("Subtitles") {
                Button("Off") { model.selectSubtitleTrack(id: nil) }
                ForEach(model.snapshot.subtitleTracks) { track in
                    Button {
                        model.selectSubtitleTrack(id: track.id)
                    } label: {
                        Label(
                            track.label,
                            systemImage: track.id == model.snapshot.selectedSubtitleTrackID
                                ? "checkmark" : ""
                        )
                    }
                    .disabled(!track.isPlayable)
                }
            }
            if model.sources.count > 1 {
                Section("Version") { versionButtons }
            }
            if !model.chapters.isEmpty {
                Menu("Chapters") {
                    ForEach(model.chapters) { chapter in
                        Button("\(BeamFormat.timecode(seconds: chapter.start))  \(chapter.title)") {
                            model.seek(to: chapter.start)
                        }
                    }
                }
            }
            Section {
                if let source = model.airPlaySource {
                    Button("Switch to a version for AirPlay") {
                        model.switchVersion(to: source.fileId)
                    }
                }
                Button("Open in another player") { model.openElsewhere() }
            }
            Section {
                Toggle("Stats for nerds", isOn: $model.isStatsOpen)
                Text("Playing with \(engineName)")
            }
        } label: {
            Label("Options", systemImage: "captions.bubble")
                .labelStyle(.iconOnly)
        }
        .buttonStyle(.glass)
    }

    private var shownPosition: Double { scrubbedTo ?? model.snapshot.position }

    private var versionButtons: some View {
        ForEach(model.sources, id: \.fileId) { source in
            Button {
                model.switchVersion(to: source.fileId)
            } label: {
                Label(
                    versionLabel(for: source),
                    systemImage: source.fileId == model.currentSource?.fileId ? "checkmark" : ""
                )
            }
        }
    }

    private func versionLabel(for source: MediaSourceView) -> String {
        let details = [
            BeamFormat.resolution(width: source.width, height: source.height),
            source.hdrFormat,
            source.videoCodec?.uppercased(),
            BeamFormat.fileSize(bytes: source.sizeBytes),
        ]
        return details.compactMap { $0 }.joined(separator: " - ")
    }

    /// Why nothing moves, for as long as nothing does.
    private func waitBanner(_ message: String) -> some View {
        HStack(spacing: BeamTheme.Spacing.compact) {
            ProgressView()
            Text(message).font(.footnote)
        }
        .beamGlassPadding()
        .beamGlassPanel()
        // Clear of the play button in the middle.
        .padding(.top, 160)
        .accessibilityElement(children: .combine)
        .allowsHitTesting(false)
    }

    private func noticeBanner(_ notice: PlayerModel.Notice) -> some View {
        VStack {
            HStack(spacing: BeamTheme.Spacing.compact) {
                Text(notice.message).font(.footnote)
                if notice.undoFileId != nil {
                    Button("Undo") { model.undoSwitch() }
                        .buttonStyle(.glass)
                }
                Button {
                    model.dismissNotice()
                } label: {
                    Label("Dismiss", systemImage: "xmark").labelStyle(.iconOnly)
                }
                .buttonStyle(.glass)
            }
            .beamGlassPadding()
            .beamGlassPanel()
            .padding(.top, 80)
            Spacer()
        }
    }

    private func subtitleOverlay(_ text: String) -> some View {
        VStack {
            Spacer()
            Text(text)
                .font(.title3)
                .multilineTextAlignment(.center)
                .padding(.horizontal, BeamTheme.Spacing.compact)
                .padding(.vertical, BeamTheme.Spacing.small)
                // A solid plate rather than glass: a subtitle has to stay
                // readable over whatever is behind it, and a translucent
                // material is the one place that guarantee fails.
                .background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                .foregroundStyle(.white)
                .padding(.bottom, model.areControlsVisible ? 160 : 60)
        }
        .allowsHitTesting(false)
    }

    private func failure(_ message: String) -> some View {
        VStack(spacing: BeamTheme.Spacing.regular) {
            Image(systemName: "exclamationmark.triangle").font(.largeTitle)
            Text(message).multilineTextAlignment(.center)
            if model.sources.count > 1 {
                Menu("Try another version") { versionButtons }
                    .buttonStyle(.glass)
            }
            Button(hasCopiedReport ? "Report copied" : "Copy report") {
                Clipboard.copy(model.playbackReport())
                hasCopiedReport = true
            }
            .buttonStyle(.glass)
            Button("Close", action: onClose).buttonStyle(.glass)
        }
        .foregroundStyle(.white)
        .padding(BeamTheme.Spacing.loose)
        .beamGlassPanel()
        .padding(BeamTheme.Spacing.loose)
    }

    private func upNextCard(_ episode: EpisodeSummary) -> some View {
        VStack(alignment: .trailing) {
            Spacer()
            HStack {
                Spacer()
                VStack(alignment: .leading, spacing: BeamTheme.Spacing.small) {
                    Text("Up next").font(.caption)
                    Text(episode.title).font(.headline).lineLimit(1)
                    HStack(spacing: BeamTheme.Spacing.small) {
                        Button("Play") { onPlayNext(episode, model.isStatsOpen) }
                            .buttonStyle(.glassProminent)
                        Button("Not now") { model.dismissUpNext() }
                            .buttonStyle(.glass)
                    }
                }
                .beamGlassPadding()
                .beamGlassPanel()
                .frame(maxWidth: 260)
            }
            .padding(BeamTheme.Spacing.loose)
        }
    }

    private var engineName: String {
        switch model.engineKind {
        case .avPlayer: "the system player"
        case .sampleBuffer: "Beam's Matroska engine"
        }
    }
}
