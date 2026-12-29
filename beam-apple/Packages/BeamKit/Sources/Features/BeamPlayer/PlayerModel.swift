import BeamCore
import BeamFFI
import BeamModel
import BeamPlayback
import Foundation
import SwiftUI
import os

/// What a player needs from the app around it.
public struct PlayerServices {
    /// Plans, sources and progress.
    public var playback: any PlaybackRepository
    /// What plays next.
    public var catalog: any CatalogRepository
    /// What the player saw, for the operator.
    public var telemetry: any TelemetryRepository
    /// The network the film comes over.
    public var network: any NetworkAvailability
    /// Makes the engine a container needs.
    ///
    /// Handed in rather than constructed here, which is what makes the model
    /// testable with `FakePlaybackEngine` and no decoder.
    public var makeEngine: @MainActor (PlaybackEngineKind) -> any PlaybackEngine
    /// Where a completed download of a media or subtitle file is, by its id,
    /// if there is one.
    public var downloadedFile: @MainActor (_ fileId: String) -> URL?
    /// Reads the cues of a subtitle file a plan offers.
    public var loadSubtitles: @Sendable (URL, PlaybackPlan) async throws -> [SubtitleCue]
    /// Fetches a sheet of scrub previews a plan offers.
    public var loadSheet: @Sendable (URL, PlaybackPlan) async throws -> Data
    /// Judges when stalls amount to a connection too slow for the file.
    public var stalls: any RebufferMonitorProtocol
    /// Judges what to do about reads that fail.
    public var recovery: any RecoveryMonitorProtocol
    /// Where the opening of the next episode is read to, if anywhere.
    public var nextFile: (any NextFilePreparing)?
    /// The memory the app may use, in bytes.
    public var memoryBytes: @MainActor () -> UInt64
    /// Milliseconds on a clock that only moves forwards.
    public var now: @MainActor () -> UInt64
    /// Waits before a read is tried again.
    public var sleep: @Sendable (Duration) async throws -> Void

    /// Memberwise, with the app's own where a test needs another.
    public init(
        playback: any PlaybackRepository,
        catalog: any CatalogRepository,
        telemetry: any TelemetryRepository,
        network: any NetworkAvailability,
        makeEngine: @escaping @MainActor (PlaybackEngineKind) -> any PlaybackEngine,
        downloadedFile: @escaping @MainActor (_ fileId: String) -> URL? = { _ in nil },
        loadSubtitles: @escaping @Sendable (URL, PlaybackPlan) async throws -> [SubtitleCue] = {
            try await SubtitleFile.cues(at: $0, for: $1)
        },
        loadSheet: @escaping @Sendable (URL, PlaybackPlan) async throws -> Data = {
            try await ServerFile.data(at: $0, for: $1)
        },
        stalls: any RebufferMonitorProtocol = RebufferMonitor(),
        recovery: any RecoveryMonitorProtocol = RecoveryMonitor(),
        nextFile: (any NextFilePreparing)? = nil,
        memoryBytes: @escaping @MainActor () -> UInt64 = { PlayerServices.availableMemory() },
        now: @escaping @MainActor () -> UInt64 = {
            UInt64(ProcessInfo.processInfo.systemUptime * 1000)
        },
        sleep: @escaping @Sendable (Duration) async throws -> Void = {
            try await Task.sleep(for: $0)
        }
    ) {
        self.playback = playback
        self.catalog = catalog
        self.telemetry = telemetry
        self.network = network
        self.makeEngine = makeEngine
        self.downloadedFile = downloadedFile
        self.loadSubtitles = loadSubtitles
        self.loadSheet = loadSheet
        self.stalls = stalls
        self.recovery = recovery
        self.nextFile = nextFile
        self.memoryBytes = memoryBytes
        self.now = now
        self.sleep = sleep
    }

    /// What the system lets this app have: all there is, on a Mac.
    public static func availableMemory() -> UInt64 {
        #if os(iOS)
        UInt64(os_proc_available_memory())
        #else
        ProcessInfo.processInfo.physicalMemory
        #endif
    }
}

/// Drives one playback session.
///
/// A session plays a *source*: one file, or a film in several parts that play
/// one after another. Everything this publishes is of the whole source -- the
/// position and duration of the film, not of the part -- and the core's part
/// timeline converts between the two. Progress is the exception, and is
/// reported against the file that is playing, at the position within it.
@MainActor
@Observable
public final class PlayerModel {
    /// Something the viewer is told while playback goes on.
    public struct Notice: Equatable {
        /// What happened.
        public let message: String
        /// The file an automatic switch left, which undoing it returns to.
        public let undoFileId: String?
    }

    /// A chapter, on the source's own timeline.
    public struct ChapterStop: Identifiable, Equatable {
        /// Its place among them all, from 0.
        public let id: Int
        /// The file's own title for it, or its number.
        public let title: String
        /// Where it starts, in seconds.
        public let start: Double
    }

    /// A link to hand to another app.
    public struct Elsewhere: Identifiable, Equatable {
        /// Opens the one file, for four hours.
        public let url: URL
        /// The link itself: each is given out once.
        public var id: URL { url }
    }

    /// The state of playback, on the source's own timeline.
    public private(set) var snapshot = PlaybackSnapshot()
    /// The surface of the engine in use, which changes when the engine does.
    public private(set) var surface: AnyViewBox?
    /// Which engine is driving, for the diagnostics row.
    public private(set) var engineKind: PlaybackEngineKind = .avPlayer
    /// What is playing.
    public let request: PlaybackRequest
    /// Every version of the title, for the version menu.
    public private(set) var sources: [MediaSourceView] = []
    /// The next episode, once one has been resolved.
    public private(set) var upNext: EpisodeSummary?
    /// What the viewer is being told, if anything.
    public private(set) var notice: Notice?
    /// The skip to offer where playback is, if any.
    public private(set) var skipOffer: SkipOffer?
    /// The chapters of the film, or of the part playing where the parts make
    /// no one timeline.
    public private(set) var chapters: [ChapterStop] = []
    /// The link to hand to another app, once asked for and until it is.
    public var elsewhere: Elsewhere?
    /// Whether the controls are on screen.
    public var areControlsVisible = true
    /// Whether the stats are over the picture: not until asked for.
    public var isStatsOpen: Bool
    /// Whether the viewer sent the offer of the next episode away.
    private var isUpNextDismissed = false
    /// The version the next episode will be played in, once chosen.
    private var nextVersion: MediaSourceView?
    /// Whether the core had the viewer told that a read is being tried again.
    private var isRetryVisible = false
    /// Whether the server did not answer when a stall had it asked.
    private var isServerUnreachable = false

    /// The plan being played, and the part of it that is.
    private var plan: PlaybackPlan?
    private var partIndex = 0
    /// Whether the viewer wants it to play, whatever it is waiting for.
    private var wantsToPlay = true
    /// Whether the viewer chose this version, so nothing else changes it.
    private var isSourcePinned: Bool

    @ObservationIgnored private let services: PlayerServices
    @ObservationIgnored private var engine: (any PlaybackEngine)?
    @ObservationIgnored private var engineState = PlaybackSnapshot()
    @ObservationIgnored private let sidecars = SidecarTracks()
    /// Module-qualified: from the macOS 27 SDK on, Foundation also exports a
    /// `ProgressReporter`, and the bare name is ambiguous.
    @ObservationIgnored private let reporter: BeamPlayback.ProgressReporter
    @ObservationIgnored private let recorder: TelemetryRecorder
    @ObservationIgnored private let nowPlaying: NowPlayingCenter
    @ObservationIgnored private let autoplayNextEpisode: Bool
    @ObservationIgnored private let quality: QualityPreference

    /// Counts the files opened, so an answer that arrives after a later one
    /// can be told apart.
    @ObservationIgnored private var opened = 0
    /// What the engine holds of the part being played.
    @ObservationIgnored private var enginePart = EnginePart.none
    /// Whether that part was left for another version, which is being planned
    /// or could not be.
    @ObservationIgnored private var hasLeftPart = false
    @ObservationIgnored private var stallBegan: UInt64?
    @ObservationIgnored private var stallWatch: Task<Void, Never>?
    /// How much film there was as the stall went on, and whether it is known
    /// to wait on a server or a network that is not there.
    @ObservationIgnored private var stallBufferedMs: UInt64 = 0
    @ObservationIgnored private var isStallOutage = false
    /// Whether the stall under way has had the server asked after.
    @ObservationIgnored private var hasAskedServer = false
    @ObservationIgnored private var serverAnswer: Task<Bool, Never>?
    @ObservationIgnored private var isJudgingStalls = false
    @ObservationIgnored private var log = PlaybackLog(beganMs: 0)
    /// The network as last heard of, and the speed measured over it.
    @ObservationIgnored private var network: NetworkState?
    @ObservationIgnored private var linkBps: UInt64?
    @ObservationIgnored private var networkWatch: Task<Void, Never>?
    /// The wait before a failed read is tried again.
    @ObservationIgnored private var retryWait: Task<Void, Never>?
    /// The next episode being got ready, and which attempt at that it is.
    @ObservationIgnored private var nextChoosing: Task<Void, Never>?
    @ObservationIgnored private var nextOpening: Task<Void, Never>?
    @ObservationIgnored private var nextAttempt = 0
    /// The stalls in the file playing, for the stats, and which file that is.
    @ObservationIgnored private var stallsFileId: String?
    @ObservationIgnored private var stallCount = 0
    @ObservationIgnored private var stalledMilliseconds: UInt64 = 0
    /// The file a smaller one was last asked for, so one verdict asks once.
    @ObservationIgnored private var downgradeAskedFrom: String?
    @ObservationIgnored private var picks = TrackPicks()
    @ObservationIgnored private let skips: SkipFollower
    /// Where the skip being made lands, so one offer is taken once.
    @ObservationIgnored private var skippingTo: Int64?
    /// The pictures shown while scrubbing.
    let previews = ScrubPreviews()
    @ObservationIgnored private var grantRenewal: Task<Void, Never>?
    /// The version left for one a television plays, which is not left again if
    /// the viewer goes back to it.
    @ObservationIgnored private var leftForReceiver: String?

    /// Work started by a control that has not finished.
    ///
    /// Exposed so a test can await it rather than sleep for longer than it
    /// guesses the work takes. A wall-clock sleep is flaky under load and
    /// hides the seam.
    @ObservationIgnored public private(set) var pendingWork: Task<Void, Never>?

    /// Build a model for one request.
    ///
    /// - Parameter isSourcePinned: whether the viewer picked the file
    ///   themselves, which no automatic switch may override.
    /// - Parameter isStatsOpen: whether the stats were open over the episode
    ///   before this one.
    public init(
        request: PlaybackRequest,
        services: PlayerServices,
        isSourcePinned: Bool = false,
        isStatsOpen: Bool = false,
        nowPlaying: NowPlayingCenter = NowPlayingCenter(),
        autoplayNextEpisode: Bool = true,
        skips: SkipPreferences = SkipPreferences(),
        quality: QualityPreference = .best
    ) {
        self.request = request
        self.services = services
        self.isSourcePinned = isSourcePinned
        self.isStatsOpen = isStatsOpen
        self.reporter = BeamPlayback.ProgressReporter(playback: services.playback)
        self.recorder = TelemetryRecorder(telemetry: services.telemetry)
        self.nowPlaying = nowPlaying
        self.autoplayNextEpisode = autoplayNextEpisode
        self.skips = SkipFollower(skips)
        self.quality = quality
    }

    deinit {
        stallWatch?.cancel()
        grantRenewal?.cancel()
        networkWatch?.cancel()
        retryWait?.cancel()
        nextChoosing?.cancel()
        nextOpening?.cancel()
    }

    // MARK: - Session

    /// Open the source and start playing.
    public func start() async {
        log = PlaybackLog(beganMs: services.now())
        followNetwork()
        nowPlaying.activate(
            commands: NowPlayingCenter.Commands(
                play: { [weak self] in self?.play() },
                pause: { [weak self] in self?.pause() },
                seek: { [weak self] seconds in self?.seek(to: seconds) },
                skipForward: { [weak self] in self?.skip(by: NowPlayingCenter.skipInterval) },
                skipBackward: { [weak self] in self?.skip(by: -NowPlayingCenter.skipInterval) }
            )
        )
        // The resume position is within the file the request names, which for a
        // film in parts is the one the viewer was last in.
        await open(fileId: request.fileId) { [request] plan in
            PartPosition(
                index: plan.startPartIndex,
                offsetMs: Self.milliseconds(request.startPositionSeconds)
            )
        }
        await resolveUpNext()
    }

    /// Tear down, reporting a final position.
    public func stop() async {
        opened += 1
        let last = sample()
        // Before the stall is closed: nothing smaller is wanted any more.
        isSourcePinned = true
        endStall()
        grantRenewal?.cancel()
        networkWatch?.cancel()
        retryWait?.cancel()
        // What was got ready is left where it is: the next episode may be why
        // this one stops.
        nextAttempt += 1
        reporter.stop()
        nowPlaying.deactivate()
        engine?.onSnapshotChange = nil
        engine?.stop()
        engine = nil
        enginePart = .none
        plan = nil
        recorder.end()
        if let last { await reporter.flush(last) }
    }

    /// The app is leaving the screen, and may not be given time later.
    public func enteredBackground() {
        report()
        recorder.flush()
    }

    // MARK: - Transport

    /// Resume, or start again from the beginning once it has ended.
    public func play() {
        wantsToPlay = true
        guard snapshot.status == .ended else {
            resumeEngine()
            return
        }
        pendingWork = Task { [weak self] in await self?.move(to: 0) }
    }

    /// Pause.
    public func pause() {
        wantsToPlay = false
        engine?.pause()
    }

    /// Toggle between playing and paused.
    public func togglePlayPause() {
        if isPlaying { pause() } else { play() }
    }

    /// Whether playback is going, or would be if the data were here.
    public var isPlaying: Bool {
        switch snapshot.status {
        case .loading, .playing, .buffering, .paused: wantsToPlay
        case .idle, .ended, .failed: false
        }
    }

    /// Move to an absolute position.
    public func seek(to seconds: Double) {
        pendingWork = Task { [weak self] in
            guard let self else { return }
            await self.move(to: seconds)
            // Forced rather than left to the interval: a seek is the clearest
            // statement there is of where the viewer wants to be.
            self.report()
        }
    }

    /// Move by a relative amount, clamped to the source.
    public func skip(by seconds: Double) {
        let target = max(0, min(snapshot.position + seconds, snapshot.duration ?? .infinity))
        seek(to: target)
    }

    private func move(to seconds: Double) async {
        guard let plan else { return }
        var offset = seconds
        if hasTimeline {
            let target = partLocate(parts: plan.parts, absoluteMs: Self.milliseconds(seconds))
            offset = Self.seconds(target.offsetMs)
            guard Int(target.index) == partIndex else {
                await openPart(Int(target.index), at: offset)
                return
            }
        }
        await engine?.seek(to: offset)
        if wantsToPlay { resumeEngine() }
    }

    /// Have the engine play what it holds.
    ///
    /// Not while a file is being opened: the engine may still hold the last
    /// one, and opening starts the new one itself.
    private func resumeEngine() {
        guard let engine, hasOpenedPart || engineState.status != .loading else { return }
        listen(to: engine)
        // A version that could not be planned leaves the last one to go back to,
        // which has a place to report and an end to act on again.
        if hasLeftPart, enginePart != .none {
            returnToPart()
            if case .failed = engineState.reading { engine.retry() }
            if case .loading = enginePart {
                // Opening it starts it, as it would have if never left.
                engineState.status = .loading
                publish()
                return
            }
        }
        engine.play()
    }

    /// Go back to the part left for a version that opened nothing.
    private func returnToPart() {
        hasLeftPart = false
        recorder.returned()
    }

    // MARK: - Skips, chapters and previews

    /// Whether the skip on offer leads out of this episode and into the next:
    /// it runs to the end, and there is a next one to play.
    public var skipPlaysNext: Bool {
        skipOffer?.reachesEnd == true && !hasNextPart && upNext?.fileId != nil
    }

    /// Skip what is playing, and report where that lands.
    ///
    /// - Returns: the next episode, where the skip leads into it, for the
    ///   caller to play. This one has then been taken to its end, which is
    ///   what counts it as watched.
    @discardableResult
    public func skipAhead() async -> EpisodeSummary? {
        guard let offer = skipOffer else { return nil }
        let next = skipPlaysNext ? nextEpisode : nil
        let end = Self.seconds(offer.endMs)
        skippingTo = offer.endMs
        // A few seconds of black after the credits are not worth staying for.
        await move(to: onTimeline(offer.reachesEnd ? engineState.duration ?? end : end))
        report()
        return next
    }

    private func updateSkip() {
        guard hasOpenedPart, let plan, plan.parts.indices.contains(partIndex) else {
            skipOffer = nil
            return
        }
        switch engineState.status {
        case .ended, .failed, .idle, .loading:
            skipOffer = nil
            return
        case .playing, .paused, .buffering:
            break
        }
        let offer = skips.offer(
            in: plan.parts[partIndex],
            at: engineState.position,
            of: engineState.duration
        )
        if offer != skipOffer { skipOffer = offer }
        guard let offer else {
            skippingTo = nil
            return
        }
        guard offer.isAutomatic, skippingTo != offer.endMs else { return }
        skippingTo = offer.endMs
        // The next episode is left to be offered, as at the end of any other.
        pendingWork = Task { [weak self] in _ = await self?.skipAhead() }
    }

    /// The chapter `seconds` is in.
    public func chapter(at seconds: Double) -> ChapterStop? {
        chapters.last { $0.start <= seconds }
    }

    private func listChapters() {
        guard let plan, plan.parts.indices.contains(partIndex) else { return }
        let parts = hasTimeline ? Array(plan.parts.indices) : [partIndex]
        var stops: [ChapterStop] = []
        for index in parts {
            for chapter in plan.parts[index].chapters {
                stops.append(
                    ChapterStop(
                        id: stops.count,
                        title: chapter.title ?? "Chapter \(stops.count + 1)",
                        start: onTimeline(Self.seconds(chapter.startMs), inPart: index)
                    )
                )
            }
        }
        chapters = stops
    }

    /// Show the picture of a moment being looked for, or none once the viewer
    /// lets go.
    public func preview(at seconds: Double?) {
        guard let seconds, let plan else {
            previews.hide()
            return
        }
        var place = PartPosition(
            index: UInt32(partIndex),
            offsetMs: Self.milliseconds(seconds)
        )
        if hasTimeline {
            place = partLocate(parts: plan.parts, absoluteMs: Self.milliseconds(seconds))
        }
        previews.show(
            plan.parts[Int(place.index)].trickplay,
            at: place.offsetMs
        ) { [load = services.loadSheet] address in
            try await load(address, plan)
        }
    }

    // MARK: - Televisions and other apps

    /// The version AirPlay can use, where the one playing is in a container
    /// only Beam's own engine opens; `nil` where there is nothing to choose.
    public var airPlaySource: MediaSourceView? {
        guard engineKind == .sampleBuffer, let fileId = currentFileId else { return nil }
        return receiverSource(sources: sources, currentFileId: fileId, receiver: .airPlay)
    }

    /// A television has taken over: see that it has a file it can play.
    private func suitReceiver() {
        guard !sources.isEmpty, let fileId = currentFileId, let from = currentSource?.fileId,
            from != leftForReceiver
        else {
            return
        }
        guard
            let source = receiverSource(
                sources: sources,
                currentFileId: fileId,
                receiver: .airPlay
            )
        else {
            notice = Notice(
                message: "This television may not be able to play any version of this title.",
                undoFileId: nil
            )
            return
        }
        guard source.fileId != from else { return }
        leftForReceiver = from
        notice = Notice(
            message: "Switched to a version this television can play",
            undoFileId: from
        )
        pendingWork = Task { [weak self] in
            await self?.switchSource(to: source.fileId, trigger: .auto)
        }
    }

    /// Get a link to what is playing for another app, and pause here.
    public func openElsewhere() {
        guard let fileId = currentFileId else { return }
        pendingWork = Task { [weak self, playback = services.playback] in
            let grant = try? await playback.mediaGrant(fileId: fileId)
            guard let self, self.currentFileId == fileId else { return }
            guard let url = grant.flatMap({ URL(string: $0.streamUrl) }) else {
                self.notice = Notice(
                    message: "The server gave no link for another player.",
                    undoFileId: nil
                )
                return
            }
            self.pause()
            self.elsewhere = Elsewhere(url: url)
        }
    }

    /// Replace the grant what is playing was opened with, in good time.
    private func renew(_ grant: MediaGrant) {
        grantRenewal?.cancel()
        grantRenewal = Task { [weak self] in
            var delay = grantRenewalDelaySecs(
                expiresAtUnix: grant.expiresAtUnix,
                nowUnix: Int64(Date().timeIntervalSince1970)
            )
            while (try? await Task.sleep(for: .seconds(Int64(delay)))) != nil {
                if await self?.renewGrant() != false { return }
                delay = 60
            }
        }
    }

    /// Open what is playing again, where it is, with a grant that lasts.
    ///
    /// - Returns: whether there is nothing more to do, rather than something
    ///   to try again.
    func renewGrant() async -> Bool {
        guard hasOpenedPart, engineState.status != .ended, let fileId = currentFileId else {
            return false
        }
        let current = opened
        guard let grant = try? await services.playback.mediaGrant(fileId: fileId) else {
            return false
        }
        // Whatever was opened meanwhile has a grant of its own.
        guard current == opened, hasOpenedPart else { return true }
        await openPart(partIndex, at: engineState.position, with: grant)
        return true
    }

    // MARK: - Tracks

    /// Choose an audio track.
    public func selectAudioTrack(id: String) {
        picks.audio = snapshot.audioTracks.first { $0.id == id }
        engine?.selectAudioTrack(id: id)
    }

    /// Choose a subtitle track, or turn them off.
    public func selectSubtitleTrack(id: String?) {
        picks.subtitle = .some(id.flatMap { id in snapshot.subtitleTracks.first { $0.id == id } })
        applySubtitleTrack(id: id)
    }

    private func applySubtitleTrack(id: String?) {
        guard let id, SidecarTracks.isSidecar(id) else {
            _ = sidecars.select(nil)
            engine?.selectSubtitleTrack(id: id)
            publish()
            return
        }
        engine?.selectSubtitleTrack(id: nil)
        guard let address = sidecars.select(id), let plan else { return }
        publish()
        pendingWork = Task { [weak self, load = services.loadSubtitles] in
            let cues = try? await load(address, plan)
            guard let self, self.sidecars.selectedID == id else { return }
            if let cues {
                self.sidecars.show(cues, for: id)
            } else {
                _ = self.sidecars.select(nil)
                self.notice = Notice(
                    message: "Those subtitles could not be loaded.",
                    undoFileId: nil
                )
            }
            self.publish()
        }
    }

    // MARK: - Versions

    /// The version that is playing.
    public var currentSource: MediaSourceView? {
        guard let fileId = currentFileId else { return nil }
        return source(holding: fileId)
    }

    /// Switch to another version, holding position.
    ///
    /// The viewer's own choice, so nothing switches away from it afterwards.
    public func switchVersion(to fileId: String) {
        guard fileId != currentSource?.fileId else { return }
        isSourcePinned = true
        notice = nil
        pendingWork = Task { [weak self] in
            await self?.switchSource(to: fileId, trigger: .manual)
        }
    }

    /// Take back an automatic switch, and stay there.
    public func undoSwitch() {
        guard let fileId = notice?.undoFileId else { return }
        switchVersion(to: fileId)
    }

    /// Stop showing the notice.
    public func dismissNotice() {
        notice = nil
    }

    private func switchSource(to fileId: String, trigger: SwitchTrigger) async {
        guard let from = currentFileId else { return }
        recorder.switched(from: from, to: fileId, trigger: trigger)
        // A moment of the whole film rather than of the part playing, so a
        // switch between a version in parts and a whole one lands on the same
        // scene.
        let position =
            plan.map {
                partAbsoluteMs(
                    parts: $0.parts,
                    index: UInt32(partIndex),
                    offsetMs: Self.milliseconds(engineState.position)
                )
            } ?? 0
        await open(fileId: fileId) { plan in
            partLocate(parts: plan.parts, absoluteMs: position)
        }
    }

    /// Sustained stalling: ask the core for a file this connection can keep up
    /// with, unless it turns out that the server is not there to send any.
    private func downgrade() {
        guard !isSourcePinned, !isJudgingStalls, causeOfStall == .slowLink, let titleId,
            let from = currentSource?.fileId ?? currentFileId, from != downgradeAskedFrom
        else {
            return
        }
        isJudgingStalls = true
        let asked = opened
        let stall = stallBegan
        pendingWork = Task { [weak self, playback = services.playback] in
            let isReachable = await self?.isServerReachable()
            self?.isJudgingStalls = false
            guard let self, let isReachable, !self.isSourcePinned, asked == self.opened else {
                return
            }
            guard isReachable else {
                if stall != nil, stall == self.stallBegan {
                    // Excused when it ends.
                    self.isStallOutage = true
                } else {
                    self.services.stalls.excuseStall()
                }
                return
            }
            self.downgradeAskedFrom = from
            let answer = try? await playback.downgradeSource(titleId: titleId, currentFileId: from)
            // The viewer may have picked a version, or left, while the core was
            // asked.
            guard let selection = answer ?? nil, !self.isSourcePinned, asked == self.opened else {
                return
            }
            self.notice = Notice(
                message: Self.message(for: selection.reason),
                undoFileId: from
            )
            await self.switchSource(to: selection.source.fileId, trigger: .auto)
        }
    }

    private static func message(for reason: SelectionReason) -> String {
        if case .downgraded(let height?) = reason {
            return "Switched to \(height)p because playback kept stalling"
        }
        return "Switched to a smaller version because playback kept stalling"
    }

    // MARK: - Up next

    /// Whether the next episode should be offered.
    ///
    /// The last thirty seconds, which is where an end card belongs: earlier
    /// interrupts the film, later is after the viewer has already reached for
    /// the back button.
    public var shouldOfferUpNext: Bool {
        guard upNext != nil, !isUpNextDismissed, !hasNextPart, let duration = snapshot.duration,
            duration > 0
        else {
            return false
        }
        return snapshot.position >= duration - 30 || snapshot.status == .ended
    }

    private func resolveUpNext() async {
        guard autoplayNextEpisode,
            let mediaId = request.mediaId,
            let episodeId = request.episodeId
        else {
            return
        }
        upNext = try? await services.catalog.upNext(showId: mediaId, currentEpisodeId: episodeId)
        prepareNext()
    }

    /// Send the offer of the next episode away.
    public func dismissUpNext() {
        isUpNextDismissed = true
        prepareNext()
    }

    /// The next episode, in the version chosen for it where one has been.
    public var nextEpisode: EpisodeSummary? {
        var episode = upNext
        if let nextVersion { episode?.fileId = nextVersion.fileId }
        return episode
    }

    /// Have the next episode as ready as the core says it should be by now.
    ///
    /// Nothing is reported for it: it has not been played.
    private func prepareNext() {
        guard let upNext, upNext.fileId != nil else { return }
        let position = UInt64(Self.milliseconds(snapshot.position))
        let step = preloadStep(
            facts: PreloadFacts(
                positionMs: position,
                durationMs: UInt64(Self.milliseconds(snapshot.duration ?? 0)),
                bufferedToMs: position + bufferedMs,
                autoplaysNext: !isUpNextDismissed && !hasNextPart,
                isMetered: isMetered,
                isStruggling: stallBegan != nil || engineState.reading != .going
            )
        )
        switch step {
        case .nothing:
            dropNext()
        case .chooseVersion:
            chooseNext(upNext)
        case .readOpening:
            chooseNext(upNext)
            openNext(upNext)
        }
    }

    private func dropNext() {
        guard nextChoosing != nil else { return }
        nextAttempt += 1
        nextChoosing?.cancel()
        nextChoosing = nil
        nextOpening?.cancel()
        nextOpening = nil
        nextVersion = nil
        services.nextFile?.drop()
    }

    private func chooseNext(_ episode: EpisodeSummary) {
        guard nextChoosing == nil else { return }
        let attempt = nextAttempt
        nextChoosing = Task { [weak self, playback = services.playback, network, quality] in
            var speed: UInt64?
            if let network {
                // Never measured now: that would take from what is playing.
                speed = await playback.linkSpeed(network: network.id, mayMeasure: false)
            }
            let selection = try? await playback.selectSource(
                mediaId: episode.id,
                policy: quality.policy,
                linkBps: speed
            )
            guard let self, attempt == self.nextAttempt else { return }
            self.nextVersion = selection?.source
        }
    }

    /// Read the opening of the version chosen, the way its player will open it.
    private func openNext(_ episode: EpisodeSummary) {
        guard nextOpening == nil, let nextFile = services.nextFile else { return }
        let attempt = nextAttempt
        nextOpening = Task { [weak self, playback = services.playback, nextChoosing] in
            await nextChoosing?.value
            guard let version = self?.nextVersion, attempt == self?.nextAttempt,
                let plan = try? await playback.playbackPlan(
                    titleId: episode.id,
                    fileId: version.fileId
                ),
                plan.parts.indices.contains(Int(plan.startPartIndex))
            else {
                return
            }
            let part = plan.parts[Int(plan.startPartIndex)]
            guard var item = self?.item(for: part, of: plan, at: 0, in: version.container),
                !item.url.isFileURL
            else {
                return
            }
            var grant: MediaGrant?
            if EngineSelector.engine(for: item) == .avPlayer {
                grant = try? await playback.mediaGrant(fileId: part.fileId)
                if let granted = grant.flatMap({ Self.item(item, openedWith: $0) }) {
                    item = granted
                } else {
                    grant = nil
                }
            }
            guard attempt == self?.nextAttempt else { return }
            nextFile.prepare(item, fileId: part.fileId, grant: grant)
        }
    }

    // MARK: - Parts

    /// Which part is playing, as the viewer would say it; `nil` for a whole
    /// file.
    public var partLabel: String? {
        guard let plan, plan.parts.count > 1 else { return nil }
        return "Part \(partIndex + 1) of \(plan.parts.count)"
    }

    private var hasNextPart: Bool {
        guard let plan else { return false }
        return partIndex + 1 < plan.parts.count
    }

    /// Whether every part's length is known, so that the parts make one
    /// timeline. Without it, each part is shown on its own.
    private var hasTimeline: Bool {
        guard let plan, plan.parts.count > 1 else { return false }
        return plan.parts.allSatisfy { $0.durationSecs != nil }
    }

    /// Where `seconds` into a part is on the source's timeline: the part
    /// playing, unless another is named.
    private func onTimeline(_ seconds: Double, inPart index: Int? = nil) -> Double {
        guard let plan, hasTimeline else { return seconds }
        return Self.seconds(
            partAbsoluteMs(
                parts: plan.parts,
                index: UInt32(index ?? partIndex),
                offsetMs: Self.milliseconds(seconds)
            )
        )
    }

    /// Whether the part's file has been opened, so its position means anything.
    private var hasOpenedPart: Bool { enginePart == .open && !hasLeftPart }

    private var currentFileId: String? {
        guard let plan, plan.parts.indices.contains(partIndex) else { return nil }
        return plan.parts[partIndex].fileId
    }

    /// The movie or the episode: a show has no files of its own.
    private var titleId: String? { request.episodeId ?? request.mediaId }

    private func source(holding fileId: String) -> MediaSourceView? {
        sources.first { source in
            source.fileId == fileId || source.parts.contains { $0.fileId == fileId }
        }
    }

    /// Open the source `fileId` belongs to, starting where `position` says
    /// within its plan.
    private func open(
        fileId: String,
        at position: (PlaybackPlan) -> PartPosition
    ) async {
        opened += 1
        let current = opened
        endStall()
        retryWait?.cancel()
        reporter.stop()
        // Stopping the last one, which reports where it got to, is not the
        // viewer pausing.
        let wantedToPlay = wantsToPlay
        engine?.pause()
        wantsToPlay = wantedToPlay
        // Until the new file is loading, whatever else the engine says is of
        // the last one.
        engine?.onSnapshotChange = nil
        hasLeftPart = true
        recorder.begin(fileId: fileId)
        engineState.status = .loading
        engineState.hasRenderedFirstFrame = false
        publish()

        let listing = titleId.flatMap { titleId in
            sources.isEmpty
                ? Task { [playback = services.playback] in
                    (try? await playback.sources(mediaId: titleId)) ?? []
                } : nil
        }
        let plan: PlaybackPlan
        do {
            plan = try await self.plan(for: fileId)
        } catch {
            if current == opened { fail(PlaybackFailure.from(error)) }
            return
        }
        guard current == opened else { return }
        self.plan = plan
        // What the engine holds is no longer part of the plan, so there is
        // nothing to go back to.
        enginePart = .none
        hasLeftPart = false
        nowPlaying.configureArtworkAccess(
            headers: plan.headers,
            trustedFingerprints: plan.trustedFingerprints,
            pinnedHost: plan.pinnedHost
        )

        let start = position(plan)
        partIndex = Int(start.index)
        if let listing {
            // The versions name the container, which decides the engine. A
            // download says it for itself, and must not wait on a server that
            // may not be there.
            if let fileId = currentFileId, services.downloadedFile(fileId) == nil {
                sources = await listing.value
                guard current == opened else { return }
            } else {
                Task { [weak self] in
                    let sources = await listing.value
                    if let self, self.sources.isEmpty { self.sources = sources }
                }
            }
        }
        await openPart(partIndex, at: Self.seconds(start.offsetMs))
    }

    private func plan(for fileId: String) async throws -> PlaybackPlan {
        do {
            return try await services.playback.playbackPlan(titleId: titleId, fileId: fileId)
        } catch {
            // Signed out, the session expired, or no server: what is
            // downloaded in full still plays, from disk.
            guard let file = services.downloadedFile(fileId) else { throw error }
            if let plan = await completeDownloadPlan(for: fileId) { return plan }
            return PlaybackPlan(
                parts: [
                    PlaybackPart(
                        fileId: fileId,
                        url: file.absoluteString,
                        durationSecs: nil,
                        sidecarSubtitles: []
                    )
                ],
                startPartIndex: 0,
                headers: [:],
                trustedFingerprints: [],
                pinnedHost: "",
                baseUrl: ""
            )
        }
    }

    /// The core's plan of the download holding `fileId`, where every part of
    /// it is on this device.
    ///
    /// While one is missing there is no plan, and the file plays alone: the
    /// other parts could not be fetched. A subtitle file that is missing is
    /// left out for the same reason.
    private func completeDownloadPlan(for fileId: String) async -> PlaybackPlan? {
        guard
            var plan = try? await services.playback.downloadedPlaybackPlan(fileId: fileId),
            plan.parts.allSatisfy({ services.downloadedFile($0.fileId) != nil })
        else {
            return nil
        }
        for index in plan.parts.indices {
            plan.parts[index].sidecarSubtitles.removeAll { subtitle in
                subtitle.sidecarId.flatMap { services.downloadedFile($0) } == nil
            }
        }
        return plan
    }

    /// Play the part at `index`, from `offset` seconds into it.
    ///
    /// - Parameter renewed: the grant to open it with, where it is being
    ///   opened again for that.
    private func openPart(
        _ index: Int,
        at offset: Double,
        with renewed: MediaGrant? = nil
    ) async {
        guard let plan, plan.parts.indices.contains(index) else { return }
        // A renewal is the renewing task's own doing, and it is not done yet.
        if renewed == nil { grantRenewal?.cancel() }
        opened += 1
        let current = opened
        let part = plan.parts[index]
        endStall()
        // Another file, which the last one's stalls say nothing about.
        services.stalls.reset()
        services.recovery.recovered()
        retryWait?.cancel()
        isRetryVisible = false
        log.stopped = nil
        // Opened again with a new grant, it is still the same one.
        if stallsFileId != part.fileId {
            stallsFileId = part.fileId
            stallCount = 0
            stalledMilliseconds = 0
        }
        // A seek can leave a version that opened nothing for another part of
        // the last one.
        if hasLeftPart { returnToPart() }
        enginePart = .none
        partIndex = index
        engineState.status = .loading
        engineState.reading = .going
        engineState.hasRenderedFirstFrame = false
        recorder.partChanged(fileId: part.fileId)

        let container = source(holding: part.fileId)?.container
        guard var item = item(for: part, of: plan, at: offset, in: container) else {
            fail(PlaybackFailure(message: "The server gave an address that cannot be played."))
            return
        }
        sidecars.offer(part.sidecarSubtitles, downloaded: services.downloadedFile)
        picks.reapply()
        listChapters()

        let kind = EngineSelector.engine(for: item)
        enginePart = .loading(current)
        var grant = renewed
        if kind == .avPlayer, !item.url.isFileURL {
            // What was read of it ahead of time was read with this one.
            if grant == nil { grant = services.nextFile?.grant(for: part.fileId) }
            if grant == nil {
                // The last file is over, whatever its engine still says of it.
                self.engine?.onSnapshotChange = nil
                self.engine?.pause()
                grant = try? await services.playback.mediaGrant(fileId: part.fileId)
                guard enginePart == .loading(current) else { return }
            }
            // Without one it plays here with the session, and no receiver is
            // given it.
            if let granted = grant.flatMap({ Self.item(item, openedWith: $0) }) {
                item = granted
            } else {
                grant = nil
            }
        }

        let engine = engine(kind)
        // Another version was asked for while the grant was: that one is
        // listened to once it opens.
        if hasLeftPart { engine.onSnapshotChange = nil }
        setBufferGoal()
        do {
            try await engine.load(item)
            // Still the part to play, even if another version has been asked
            // for since: that one may never open.
            guard enginePart == .loading(current) else { return }
            enginePart = .open
            if !hasLeftPart, wantsToPlay { engine.play() }
            if let grant { renew(grant) }
        } catch {
            guard enginePart == .loading(current) else { return }
            enginePart = .none
            if !hasLeftPart { fail(PlaybackFailure.from(error)) }
        }
    }

    private func item(
        for part: PlaybackPart,
        of plan: PlaybackPlan,
        at offset: Double,
        in container: String?
    ) -> PlaybackItem? {
        if let file = services.downloadedFile(part.fileId) {
            return PlaybackItem(
                url: file,
                container: EngineSelector.container(ofFileAt: file) ?? container,
                startPositionSeconds: offset,
                request: request
            )
        }
        guard let url = URL(string: part.url) else { return nil }
        return PlaybackItem(
            url: url,
            headers: plan.headers,
            trustedFingerprints: plan.trustedFingerprints,
            pinnedHost: plan.pinnedHost,
            container: container,
            startPositionSeconds: offset,
            request: request
        )
    }

    /// `item` opened with `grant` in place of the session: what an AirPlay
    /// receiver is handed is the item itself, so it holds nothing more
    /// (ADR-0022).
    private static func item(
        _ item: PlaybackItem,
        openedWith grant: MediaGrant
    ) -> PlaybackItem? {
        guard let url = URL(string: grant.streamUrl) else { return nil }
        return PlaybackItem(
            url: url,
            trustedFingerprints: item.trustedFingerprints,
            pinnedHost: item.pinnedHost,
            container: item.container,
            startPositionSeconds: item.startPositionSeconds,
            request: item.request
        )
    }

    /// The engine of `kind`: the one in use if it is, and otherwise a new one
    /// in its place.
    private func engine(_ kind: PlaybackEngineKind) -> any PlaybackEngine {
        if let engine, kind == engineKind {
            listen(to: engine)
            return engine
        }
        engine?.onSnapshotChange = nil
        engine?.stop()

        let engine = services.makeEngine(kind)
        listen(to: engine)
        self.engine = engine
        engineKind = kind
        surface = AnyViewBox(engine.makeVideoView())
        return engine
    }

    // MARK: - What the engine reports

    private func listen(to engine: any PlaybackEngine) {
        engine.onSnapshotChange = { [weak self] snapshot in self?.apply(snapshot) }
    }

    private func apply(_ state: PlaybackSnapshot) {
        let before = engineState.status
        let wasExternal = engineState.isExternal
        let readingBefore = engineState.reading
        engineState = state

        switch state.status {
        case .ended where before != .ended && hasOpenedPart:
            report()
            if hasNextPart {
                enginePart = .none
                wantsToPlay = true
                pendingWork = Task { [weak self, next = partIndex + 1] in
                    await self?.openPart(next, at: 0)
                }
            } else {
                wantsToPlay = false
                reporter.stop()
                recorder.flush()
            }
        case .playing where before != .playing:
            wantsToPlay = true
            reporter.start { [weak self] in self?.sample() }
        case .paused where before == .playing || before.isBuffering:
            // By the viewer, here or in the system's own controls. Forced
            // rather than left to the interval: a pause is exactly where
            // someone stops.
            wantsToPlay = false
            reporter.stop()
            report()
            recorder.flush()
        case .failed(let failure):
            reporter.stop()
            recorder.failed(failure, audioTrackIndex: audioTrackIndex)
        default:
            break
        }

        if state.hasRenderedFirstFrame {
            recorder.firstFrame(audioTrackIndex: audioTrackIndex)
            if log.firstPictureMs == nil { log.firstPictureMs = services.now() - log.beganMs }
        }
        reapplyPicks()
        // The end of a part with another to come is not the end.
        if state.status == .ended, hasNextPart { engineState.status = .loading }
        publish()
        updateSkip()

        if state.status == .buffering(.stall) { beginStall() } else { endStall() }
        if state.isExternal, !wasExternal { suitReceiver() }
        prepareNext()
        // Last, since giving up has the engine report again from in here.
        if state.reading != readingBefore { readingChanged(to: state.reading) }
    }

    private func fail(_ failure: PlaybackFailure) {
        var failed = engineState
        failed.status = .failed(failure)
        apply(failed)
    }

    /// Put the engine's state on the source's timeline, with the subtitle files
    /// beside it.
    private func publish() {
        var shown = engineState
        if let plan, hasTimeline {
            shown.position = onTimeline(engineState.position)
            shown.duration = Self.seconds(
                partAbsoluteMs(parts: plan.parts, index: UInt32(plan.parts.count), offsetMs: 0)
            )
        }
        shown.subtitleTracks += sidecars.tracks
        if let selected = sidecars.selectedID {
            shown.selectedSubtitleTrackID = selected
            shown.activeSubtitleText = sidecars.text(at: engineState.position)
        }
        snapshot = shown
        nowPlaying.update(request: request, snapshot: shown)
    }

    /// Which of the source's `audioTracks` is playing.
    ///
    /// An engine lists a file's audio in the file's order, which is the order
    /// the server indexed it in. AVFoundation lists none at all when there is
    /// only one to choose.
    private var audioTrackIndex: UInt32? {
        let tracks = engineState.audioTracks
        if let index = tracks.firstIndex(where: { $0.id == engineState.selectedAudioTrackID }) {
            return UInt32(index)
        }
        return currentSource?.audioTracks.count == 1 ? 0 : nil
    }

    /// Choose again, in a file just opened, what the viewer chose in the last.
    private func reapplyPicks() {
        if let track = picks.takeAudio(from: engineState.audioTracks) {
            engine?.selectAudioTrack(id: track.id)
        }
        let subtitles = engineState.subtitleTracks + sidecars.tracks
        switch picks.takeSubtitle(from: subtitles) {
        case .none: break
        case .some(let track): applySubtitleTrack(id: track?.id)
        }
    }

    // MARK: - Reads that fail

    /// What to say over the picture while the film waits on the connection.
    public var waitMessage: String? {
        if case .failed = snapshot.status { return nil }
        if isServerUnreachable { return "The server cannot be reached. Trying again..." }
        // The core has a failed read kept quiet while there is film left, and
        // it can run out before the next attempt.
        guard snapshot.reading != .going, isRetryVisible || snapshot.status.isWaiting else {
            return nil
        }
        return "Reconnecting..."
    }

    private var bufferedMs: UInt64 { UInt64(Self.milliseconds(engineState.bufferedAhead)) }

    private func readingChanged(to reading: ReadState) {
        switch reading {
        case .going:
            services.recovery.recovered()
            retryWait?.cancel()
            isRetryVisible = false
            isServerUnreachable = false
        case .retrying:
            break
        case .failed(let failure):
            if stallBegan != nil { isStallOutage = true }
            let step = services.recovery.readFailed(
                nowMs: services.now(),
                bufferedMs: bufferedMs,
                failure: failure
            )
            switch step {
            case .retry(let afterMs, let isVisible):
                log.retries += 1
                isRetryVisible = isVisible
                retryWait?.cancel()
                retryWait = Task { [weak self, sleep = services.sleep] in
                    try? await sleep(.milliseconds(Int64(afterMs)))
                    guard !Task.isCancelled else { return }
                    self?.engine?.retry()
                }
            case .stop(let cause):
                log.stopped = cause
                engine?.giveUp(PlaybackFailure(stoppedBy: cause))
            }
        }
    }

    /// Read on at once, without waiting for the next attempt.
    private func readAgain() {
        retryWait?.cancel()
        engine?.retry()
    }

    // MARK: - The network

    private var isMetered: Bool { network?.isMetered ?? false }

    private func followNetwork() {
        networkWatch?.cancel()
        networkWatch = Task { [weak self, updates = services.network.updates()] in
            for await network in updates { self?.networkChanged(to: network) }
        }
    }

    private func networkChanged(to new: NetworkState) {
        let before = network
        network = new
        if before?.isMetered != new.isMetered { setBufferGoal() }
        prepareNext()
        guard new.isAvailable else {
            if stallBegan != nil { isStallOutage = true }
            return
        }
        if before?.id != new.id {
            Task { [weak self, playback = services.playback] in
                let speed = await playback.linkSpeed(network: new.id, mayMeasure: false)
                if self?.network?.id == new.id { self?.linkBps = speed }
            }
        }
        // A connection made over the last network is as dead as one that broke.
        guard let before, !before.isAvailable || before.id != new.id else { return }
        if services.recovery.networkReturned() || stallBegan != nil { readAgain() }
    }

    private func setBufferGoal() {
        engine?.bufferGoal = bufferGoal(
            averageBps: currentSource?.averageBitRate(ofFile: currentFileId),
            memoryBytes: services.memoryBytes(),
            isMetered: isMetered
        )
    }

    /// Ask whether the server answers at all, once however many want to know.
    private func isServerReachable() async -> Bool {
        let asking =
            serverAnswer
            ?? Task { [playback = services.playback] in await playback.isServerReachable() }
        serverAnswer = asking
        let isReachable = await asking.value
        serverAnswer = nil
        return isReachable
    }

    // MARK: - Stalls

    /// How long a stall lasts, in milliseconds, before the server is asked
    /// whether it is there: the core's `ASK_SERVER_AFTER_MS`.
    private static let askServerAfterMs: UInt64 = 5_000

    /// What the stall under way, or the last one, waited for, as far as is
    /// known.
    private var causeOfStall: StallCause {
        stallCause(bufferedMs: stallBufferedMs, isReachable: isStallOutage ? false : nil)
    }

    private func beginStall() {
        guard stallBegan == nil else { return }
        let now = services.now()
        stallBegan = now
        stallBufferedMs = bufferedMs
        isStallOutage = network?.isAvailable == false || engineState.reading != .going
        hasAskedServer = false
        if services.stalls.stallStarted(nowMs: now) { downgrade() }
        stallWatch = Task { [weak self] in
            // One long stall counts too, and nothing happens while it lasts.
            while (try? await Task.sleep(for: .seconds(1))) != nil {
                self?.checkStall()
            }
        }
    }

    /// Ask whether a stall under way has gone on too long.
    func checkStall() {
        guard let began = stallBegan else { return }
        let now = services.now()
        stallBufferedMs = bufferedMs
        if services.stalls.poll(nowMs: now) { downgrade() }

        // Reads that fail speak for themselves. While the server is not there
        // it is asked again, to tell when it is.
        guard now >= began + Self.askServerAfterMs, engineState.reading == .going,
            serverAnswer == nil, !hasAskedServer || isServerUnreachable
        else {
            return
        }
        hasAskedServer = true
        Task { [weak self] in
            let isReachable = await self?.isServerReachable()
            guard let self, let isReachable, began == self.stallBegan else { return }
            let hasReturned = isReachable && self.isServerUnreachable
            self.isServerUnreachable = !isReachable
            if !isReachable { self.isStallOutage = true }
            if hasReturned { self.readAgain() }
        }
    }

    private func endStall() {
        guard let began = stallBegan else { return }
        stallBegan = nil
        stallWatch?.cancel()
        stallWatch = nil
        isServerUnreachable = false
        let now = services.now()
        let length = now - min(began, now)
        stallCount += 1
        stalledMilliseconds += length
        recorder.stalled(milliseconds: length)
        let cause = causeOfStall
        log.stalls.append(
            ReportedStall(
                atMs: began - min(log.beganMs, began),
                durationMs: length,
                cause: cause
            )
        )
        let isSustained = services.stalls.stallEnded(nowMs: now)
        if cause != .slowLink {
            // Another file would not have spared the viewer this one.
            services.stalls.excuseStall()
        } else if isSustained {
            downgrade()
        }
    }

    // MARK: - Stats

    /// What playback is doing, as of now.
    func statRows() -> [StatRow] {
        // The catalogue describes the tracks of a source's first part alone.
        let isFirstPart = partIndex == 0
        let source = currentSource
        var audio: AudioTrackView?
        if isFirstPart, let source, let index = audioTrackIndex.map(Int.init),
            source.audioTracks.indices.contains(index)
        {
            audio = source.audioTracks[index]
        }
        return StatRow.rows(
            for: PlaybackReading(
                engine: engineKind,
                snapshot: engineState,
                measured: engine?.stats() ?? PlaybackStats(),
                source: source,
                fileId: currentFileId,
                isFirstPart: isFirstPart,
                audio: audio,
                stallCount: stallCount,
                stalledSeconds: Double(stalledMilliseconds) / 1000
            )
        )
    }

    /// How playback went, as text to hand to whoever runs the server.
    func playbackReport() -> String {
        let source = currentSource
        let measured = engine?.stats() ?? PlaybackStats()
        return describePlaybackReport(
            report: PlaybackReport(
                client: PlaybackLog.client,
                container: source?.container,
                videoCodec: source?.videoCodec ?? measured.videoCodec,
                audioCodec: source?.audioTracks.first?.codec ?? measured.audioCodec,
                height: source?.height ?? measured.height.map { UInt32(clamping: $0) },
                requiredBps: source?.requiredBps,
                linkBps: linkBps,
                isMetered: isMetered,
                firstPictureMs: log.firstPictureMs,
                positionMs: UInt64(Self.milliseconds(engineState.position)),
                stalls: log.stalls,
                retries: log.retries,
                stopped: log.stopped
            )
        )
    }

    // MARK: - Progress

    /// Where the file that is playing has got to.
    private func sample() -> BeamPlayback.ProgressReporter.Sample? {
        guard hasOpenedPart, let plan, let fileId = currentFileId else { return nil }
        return BeamPlayback.ProgressReporter.Sample(
            fileId: fileId,
            position: engineState.position,
            duration: engineState.duration ?? plan.parts[partIndex].durationSecs
        )
    }

    /// Report the position now.
    private func report() {
        guard let sample = sample() else { return }
        Task { [reporter] in await reporter.flush(sample) }
    }

    private static func milliseconds(_ seconds: Double) -> Int64 {
        seconds.isFinite ? Int64(max(0, seconds) * 1000) : 0
    }

    private static func seconds(_ milliseconds: Int64) -> Double {
        Double(milliseconds) / 1000
    }
}

extension PlaybackStatus {
    fileprivate var isBuffering: Bool {
        if case .buffering = self { return true }
        return false
    }
}

/// What the engine holds of the part a plan is playing.
private enum EnginePart: Equatable {
    /// Nothing: it has yet to be loaded, would not load, or has ended with
    /// another to come.
    case none
    /// It is being loaded, by the opening of this number.
    case loading(Int)
    /// It has been opened.
    case open
}

/// The tracks the viewer chose, to choose again in the next file.
///
/// A track's id is only good within one file, so the same track in the next one
/// is the one with the same name and language, or failing that the language.
private struct TrackPicks {
    var audio: PlaybackTrack?
    /// `nil` with nothing chosen, and `.some(nil)` for off.
    var subtitle: PlaybackTrack??

    private var needsAudio = false
    private var needsSubtitle = false

    /// Another file is being opened.
    mutating func reapply() {
        needsAudio = audio != nil
        needsSubtitle = subtitle != nil
    }

    /// The audio track to choose, once `tracks` are known.
    mutating func takeAudio(from tracks: [PlaybackTrack]) -> PlaybackTrack? {
        guard needsAudio, !tracks.isEmpty, let audio else { return nil }
        needsAudio = false
        return Self.match(audio, in: tracks)
    }

    /// The subtitle track to choose, `.some(nil)` for off, or `nil` while there
    /// is nothing to do.
    mutating func takeSubtitle(from tracks: [PlaybackTrack]) -> PlaybackTrack?? {
        guard needsSubtitle, let subtitle, !tracks.isEmpty else { return nil }
        guard let subtitle else {
            needsSubtitle = false
            return .some(nil)
        }
        // An engine's tracks can arrive after the files beside them.
        guard let match = Self.match(subtitle, in: tracks) else { return nil }
        needsSubtitle = false
        return .some(match)
    }

    private static func match(
        _ track: PlaybackTrack,
        in tracks: [PlaybackTrack]
    ) -> PlaybackTrack? {
        let playable = tracks.filter(\.isPlayable)
        return playable.first { $0.label == track.label && $0.languageCode == track.languageCode }
            ?? playable.first {
                track.languageCode != nil && $0.languageCode == track.languageCode
            }
    }
}

/// Carries an erased view out of the model.
///
/// `AnyView` in an `@Observable` property would make every snapshot change
/// re-evaluate the video surface; boxing it means the surface is created once
/// and the observation tracks the box's identity rather than the view.
public struct AnyViewBox: Identifiable {
    /// Stable for the life of the box.
    public let id = UUID()
    /// The erased surface.
    public let view: AnyView

    /// Wrap a view.
    public init(_ view: AnyView) {
        self.view = view
    }
}
