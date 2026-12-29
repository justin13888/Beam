import AVFoundation
import AVKit
import BeamFFI
import BeamModel
import Foundation
import SwiftUI

/// The preferred engine: `AVPlayer`, wherever AVFoundation can open the file.
///
/// Using Apple's player where it is capable is a deliberate best practice, not
/// laziness. It brings Picture in Picture, AirPlay, the system transport and
/// remote-control integration, the Now Playing card, and buffering, seeking
/// and audio-session behaviour that has been tuned for a decade. Every one of
/// those would have to be rebuilt on top of `SampleBufferEngine`, and none of
/// them would be as good.
///
/// Two things here are Beam-specific and are the reason this is not simply
/// `VideoPlayer(player:)`:
///
/// - **The credential.** An AirPlay receiver is handed the item's address and
///   its cookies, so an item is normally opened with a media grant, which
///   opens that one file for four hours (ADR-0022). Where none could be had,
///   `AVURLAssetHTTPCookiesKey` is how the session cookie reaches
///   AVFoundation's own loader, which does its own range requests and never
///   goes through `URLSession` -- and that item is kept off every receiver.
/// - **The trust decision.** AVFoundation exposes no `URLSession` delegate, so
///   a user-accepted certificate would be rejected before a byte was fetched.
///   `AVAssetResourceLoaderDelegate`'s authentication-challenge callback is the
///   one hook it offers, and it is what makes a self-hosted LAN server work.
@MainActor
public final class AVPlayerEngine: NSObject, PlaybackEngine {
    public private(set) var snapshot = PlaybackSnapshot()
    public var onSnapshotChange: (@MainActor (PlaybackSnapshot) -> Void)?
    public var bufferGoal: BufferGoal? {
        didSet { applyBufferGoal() }
    }
    /// Where the opening of a file may have been read already.
    public var nextFile: NextFile?

    private let player = AVPlayer()
    /// What was loaded, to be opened again after a read failed.
    private var source: PlaybackItem?
    /// Counts what was loaded, which opening it again does not.
    private var loads = 0
    private var item: AVPlayerItem?
    private var timeObserver: Any?
    private var statusObservation: NSKeyValueObservation?
    private var bufferObservation: NSKeyValueObservation?
    private var clockObservation: NSKeyValueObservation?
    private var receiverObservation: NSKeyValueObservation?
    private var watchers: [Task<Void, Never>] = []
    private var activity = PlaybackActivity()
    /// Whether the tracks of the item are known, or known not to be.
    private var hasLoadedTracks = false
    /// Whether the surface has a frame of the item to show.
    private let surface = PlayerSurface()
    /// The asset of `item`, with what answers for its server.
    private var opened: OpenedAsset?
    /// The tracks in use when the item was given up for another of the same
    /// file, which chooses its own.
    private var tracksInUse: (audio: String?, subtitle: String?)?
    // Cached when the item becomes ready. The synchronous accessor is
    // deprecated, and the async one cannot be called from `selectAudioTrack`,
    // which the transport menu invokes without awaiting.
    private var audibleGroup: AVMediaSelectionGroup?
    private var legibleGroup: AVMediaSelectionGroup?

    /// A player with no item loaded.
    public override init() {
        super.init()
        player.automaticallyWaitsToMinimizeStalling = true
    }

    deinit {
        // `deinit` is nonisolated and cannot touch main-actor state, but a
        // `Task` is `Sendable` and cancelling one is safe from anywhere. That
        // is why end-of-item is watched through `NotificationCenter`'s async
        // sequence rather than a block observer: a block observer would be
        // retained by the notification centre with no way to remove it here.
        for watcher in watchers { watcher.cancel() }
    }

    /// The picture alone. AVFoundation counts dropped frames and measures the
    /// connection for a streaming playlist, and Beam serves files.
    public func stats() -> PlaybackStats {
        var stats = PlaybackStats()
        // A receiver shows the picture, and this device knows nothing of it.
        guard let item, !player.isExternalPlaybackActive else { return stats }
        let size = item.presentationSize
        if size.width > 0, size.height > 0 {
            stats.width = Int(size.width)
            stats.height = Int(size.height)
        }
        var frameRate: Float = 0
        for track in item.tracks { frameRate = max(frameRate, track.currentVideoFrameRate) }
        if frameRate > 0 { stats.frameRate = Double(frameRate) }
        return stats
    }

    public func makeVideoView() -> AnyView {
        AnyView(SystemPlayerView(player: player, surface: surface))
    }

    public func load(_ item: PlaybackItem) async throws {
        loads += 1
        source = item
        tracksInUse = nil
        snapshot = PlaybackSnapshot()
        activity.load(at: item.startPositionSeconds)
        // A receiver is sent whatever the player holds, its cookies included:
        // forbidden before such an item is held, and allowed once it is not.
        let mayLeave = Self.mayLeaveThisDevice(item)
        if !mayLeave { player.allowsExternalPlayback = false }
        update {
            $0.position = item.startPositionSeconds
            $0.isExternal = player.isExternalPlaybackActive
        }

        open(nextFile?.takeAsset(for: item.url) ?? OpenedAsset(item))
        player.allowsExternalPlayback = mayLeave

        if item.startPositionSeconds > 0 {
            await seek(to: item.startPositionSeconds)
        }
    }

    /// Play what `opened` holds in place of the item before it.
    private func open(_ opened: OpenedAsset) {
        detach()
        let playerItem = AVPlayerItem(asset: opened.asset)
        self.opened = opened
        item = playerItem
        applyBufferGoal()
        // Replaced rather than removed first, so the next part of a film can
        // take over in Picture in Picture instead of closing it.
        player.replaceCurrentItem(with: playerItem)
        observe(playerItem)
    }

    private func applyBufferGoal() {
        guard let bufferGoal else { return }
        item?.preferredForwardBufferDuration = Double(bufferGoal.aheadMs) / 1000
    }

    public func play() {
        activity.play()
        // An item opened again plays once it is back at its position.
        if snapshot.reading == .going { player.play() }
        update()
    }

    public func pause() {
        activity.pause()
        player.pause()
        update()
    }

    public func seek(to seconds: Double) async {
        let target = max(0, seconds)
        let current = loads
        activity.beginSeek(to: target)
        update { $0.position = target }
        // Zero tolerance: a viewer who drags to a chapter boundary means that
        // boundary, and AVPlayer's default tolerance can land seconds away.
        _ = await player.seek(
            to: CMTime(seconds: target, preferredTimescale: 600),
            toleranceBefore: .zero,
            toleranceAfter: .zero
        )
        // Something else may have been loaded meanwhile, which counts its own.
        guard current == loads else { return }
        activity.endSeek(at: target)
        update()
    }

    public func selectAudioTrack(id: String) {
        select(id: id, in: .audible) { $0.selectedAudioTrackID = id }
    }

    public func selectSubtitleTrack(id: String?) {
        guard let id else {
            if let group = mediaGroup(.legible) {
                item?.select(nil, in: group)
            }
            update { $0.selectedSubtitleTrackID = nil }
            return
        }
        select(id: id, in: .legible) { $0.selectedSubtitleTrackID = id }
    }

    /// AVPlayer does not go on with an item whose read failed, and one whose
    /// connection died with the network can wait on it for minutes. So the file
    /// is opened again, and what was buffered is lost with the item.
    public func retry() {
        guard let source, !activity.status.isOver else { return }
        if hasLoadedTracks {
            tracksInUse = (snapshot.selectedAudioTrackID, snapshot.selectedSubtitleTrackID)
        }
        // Before the player is paused, which is not the viewer's doing.
        activity.clock(isRunning: false)
        update {
            $0.reading = .retrying
            $0.bufferedAhead = 0
        }
        player.pause()
        open(OpenedAsset(source))
    }

    public func giveUp(_ failure: PlaybackFailure) {
        activity.fail(failure)
        player.pause()
        update()
    }

    public func stop() {
        loads += 1
        source = nil
        detach()
        player.pause()
        player.replaceCurrentItem(with: nil)
        activity = PlaybackActivity()
        update()
    }

    // MARK: - Internals

    /// Let go of the item, without touching the player that shows it.
    private func detach() {
        if let timeObserver {
            player.removeTimeObserver(timeObserver)
            self.timeObserver = nil
        }
        for watcher in watchers { watcher.cancel() }
        watchers = []
        statusObservation = nil
        bufferObservation = nil
        clockObservation = nil
        receiverObservation = nil
        opened = nil
        audibleGroup = nil
        legibleGroup = nil
        hasLoadedTracks = false
        item = nil
    }

    /// Whether an AirPlay receiver may be handed `item`: only where doing so
    /// gives away no credential of the viewer's (ADR-0022).
    static func mayLeaveThisDevice(_ item: PlaybackItem) -> Bool {
        item.headers.isEmpty
    }

    /// Whether the player would hand what it holds to a receiver.
    var allowsExternalPlayback: Bool { player.allowsExternalPlayback }

    /// What AVFoundation's own loader needs to be let in.
    ///
    /// The loader never goes through `URLSession`, so it sees no
    /// `HTTPCookieStorage` unless told to. A cookie is all it can be given:
    /// there is no public option for another header, and the core sends none.
    static func assetOptions(headers: [String: String], url: URL) -> [String: Any] {
        let cookies = headers.filter { $0.key.lowercased() == "cookie" }
            .flatMap { Self.cookies(from: $0.value, url: url) }
        return cookies.isEmpty ? [:] : [AVURLAssetHTTPCookiesKey: cookies]
    }

    /// The cookie-name prefix whose rules (`Secure`, host-only, `Path=/`) a
    /// cookie store may enforce (ADR-0023).
    static let hostCookiePrefix = "__Host-"

    /// Parse a `Cookie:` header value into cookies scoped to `url`.
    ///
    /// The core presents the session as `__Host-beam_session`. Over HTTPS
    /// that cookie is rebuilt to the prefix's own rules -- `Secure`,
    /// host-only (an origin URL, no explicit domain), `Path=/` -- so a loader
    /// that enforces them keeps it rather than dropping it and getting a 401.
    /// Over plain HTTP no cookie can meet those rules, and the URL the client
    /// dials does not say which name the server accepts: that follows the
    /// server's `cookie_secure`, not the scheme. A server reached directly
    /// over LAN HTTP may still be configured for the TLS proxy in front of it
    /// (`cookie_secure` on), and it refuses the unprefixed name. So the
    /// cookie goes out under both names, neither `Secure`: `beam_session`,
    /// which a plain-HTTP server accepts and which no store has reason to
    /// drop, and `__Host-beam_session` as the server issued it, which a
    /// `cookie_secure` server accepts wherever the store keeps it. A server
    /// reads the name it trusts first and ignores the other (ADR-0023).
    static func cookies(from headerValue: String, url: URL) -> [HTTPCookie] {
        guard url.host() != nil else { return [] }
        let isHTTPS = url.scheme?.lowercased() == "https"
        return headerValue.split(separator: ";").flatMap { pair -> [HTTPCookie] in
            let trimmed = pair.trimmingCharacters(in: .whitespaces)
            guard let separator = trimmed.firstIndex(of: "=") else { return [] }
            let name = String(trimmed[trimmed.startIndex..<separator])
            let value = String(trimmed[trimmed.index(after: separator)...])
            guard !name.isEmpty, !value.isEmpty else { return [] }
            func cookie(named name: String, secure: Bool) -> HTTPCookie? {
                var properties: [HTTPCookiePropertyKey: Any] = [
                    .name: name,
                    .value: value,
                    .originURL: url,
                    .path: "/",
                    .version: "0",
                ]
                if secure { properties[.secure] = "TRUE" }
                return HTTPCookie(properties: properties)
            }
            guard name.hasPrefix(Self.hostCookiePrefix) else {
                return [cookie(named: name, secure: false)].compactMap { $0 }
            }
            let unprefixed = String(name.dropFirst(Self.hostCookiePrefix.count))
            guard !unprefixed.isEmpty else { return [] }
            if isHTTPS {
                return [cookie(named: name, secure: true)].compactMap { $0 }
            }
            // Not `.secure`: a self-hosted server on a LAN is routinely plain
            // HTTP, and a secure cookie would never be sent there.
            return [
                cookie(named: unprefixed, secure: false),
                cookie(named: name, secure: false),
            ].compactMap { $0 }
        }
    }

    private func observe(_ playerItem: AVPlayerItem) {
        statusObservation = playerItem.observe(\.status, options: [.new]) { [weak self] item, _ in
            Task { @MainActor [weak self] in
                guard let self, item === self.item else { return }
                switch item.status {
                case .readyToPlay:
                    self.loadTracks(of: item)
                    self.activity.becameReady()
                    self.update {
                        $0.duration = item.duration.seconds.isFinite ? item.duration.seconds : nil
                        $0.isSeekable = !item.seekableTimeRanges.isEmpty
                    }
                    if self.snapshot.reading != .going { self.resume(item) }
                case .failed:
                    self.fail(with: item.error)
                default:
                    break
                }
            }
        }

        bufferObservation = playerItem.observe(\.loadedTimeRanges, options: [.new]) {
            [weak self] item, _ in
            Task { @MainActor [weak self] in
                guard let self, item === self.item else { return }
                let ahead =
                    item.loadedTimeRanges
                    .map { $0.timeRangeValue }
                    .map { CMTimeGetSeconds($0.start + $0.duration) }
                    .max() ?? 0
                self.update { $0.bufferedAhead = max(0, ahead - $0.position) }
            }
        }

        clockObservation = player.observe(\.timeControlStatus, options: [.new]) {
            [weak self] _, _ in
            Task { @MainActor [weak self] in self?.clockChanged() }
        }

        receiverObservation = player.observe(\.isExternalPlaybackActive, options: [.new]) {
            [weak self] _, _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                let isExternal = self.player.isExternalPlaybackActive
                self.update { $0.isExternal = isExternal }
            }
        }

        timeObserver = player.addPeriodicTimeObserver(
            forInterval: CMTime(seconds: 0.25, preferredTimescale: 600),
            queue: .main
        ) { [weak self] time in
            guard let self else { return }
            MainActor.assumeIsolated { self.observe(time: time.seconds) }
        }

        watchers = [
            Task { [weak self] in
                let notifications = NotificationCenter.default.notifications(
                    named: .AVPlayerItemDidPlayToEndTime,
                    object: playerItem
                )
                for await _ in notifications {
                    guard !Task.isCancelled else { return }
                    self?.activity.end()
                    self?.update()
                }
            },
            // A connection lost mid-film ends playback here and leaves the
            // item's own status as it was.
            Task { [weak self] in
                let notifications = NotificationCenter.default.notifications(
                    named: .AVPlayerItemFailedToPlayToEndTime,
                    object: playerItem
                )
                .map { $0.userInfo?[AVPlayerItemFailedToPlayToEndTimeErrorKey] as? any Error }
                for await error in notifications {
                    guard !Task.isCancelled else { return }
                    // It was playing, so the pause this comes with is not the
                    // viewer's.
                    self?.activity.play()
                    self?.fail(with: error ?? playerItem.error)
                }
            },
        ]
    }

    /// An item opened again can be played: go on from where the last one was.
    private func resume(_ item: AVPlayerItem) {
        Task { [weak self] in
            guard let self else { return }
            _ = await self.player.seek(
                to: CMTime(seconds: self.snapshot.position, preferredTimescale: 600),
                toleranceBefore: .zero,
                toleranceAfter: .zero
            )
            guard item === self.item, !self.activity.status.isOver else { return }
            self.update { $0.reading = .going }
            if self.activity.wantsToPlay { self.player.play() }
        }
    }

    /// The player's clock started, stopped or began to wait.
    private func clockChanged() {
        // An item that failed pauses the player, which nobody asked for.
        guard let item, item.status != .failed, snapshot.reading == .going else { return }
        // Before anything is made of a wait: one that began where the system's
        // own controls moved to is that seek's.
        let position = observed(position: player.currentTime().seconds)
        switch player.timeControlStatus {
        case .playing:
            activity.play()
            activity.clock(isRunning: true)
        case .waitingToPlayAtSpecifiedRate:
            activity.play()
            activity.clock(isRunning: false)
        case .paused:
            // By the system's controls, an interruption or the end; ours
            // already said so.
            activity.pause()
        @unknown default:
            break
        }
        update { $0.position = position }
    }

    /// The clock ticked. Not private, so a test can tick it without media.
    func observe(time seconds: Double) {
        let position = observed(position: seconds)
        if hasLoadedTracks, surface.isReadyForDisplay() { activity.showedPicture() }
        update { $0.position = position }
    }

    /// Take in where the clock is, and answer the position to show for it.
    ///
    /// The caller sets it inside `update`, which announces only what changes
    /// there: on a plain tick the position is all that does.
    private func observed(position seconds: Double) -> Double {
        // Nor while the file is opened again, when the clock is at its start.
        guard seconds.isFinite, !activity.isSeeking, snapshot.reading == .going else {
            return snapshot.position
        }
        activity.observe(position: seconds)
        return seconds
    }

    private func fail(with error: (any Error)?) {
        guard !activity.status.isOver else { return }
        let failure =
            error.map(PlaybackFailure.from)
            ?? PlaybackFailure(message: "This file could not be played on this device.")
        guard let readFailure = failure.readFailure else {
            activity.fail(failure)
            update()
            return
        }
        // The item and its notification can both say so.
        if case .failed = snapshot.reading { return }
        activity.clock(isRunning: false)
        update {
            $0.reading = .failed(readFailure)
            $0.bufferedAhead = 0
        }
    }

    private func loadTracks(of item: AVPlayerItem) {
        Task { [weak self] in
            let audible = try? await item.asset.loadMediaSelectionGroup(for: .audible)
            let legible = try? await item.asset.loadMediaSelectionGroup(for: .legible)
            guard let self, item === self.item else { return }
            self.audibleGroup = audible
            self.legibleGroup = legible
            self.hasLoadedTracks = true
            self.update {
                $0.audioTracks = Self.tracks(in: audible)
                $0.subtitleTracks = Self.tracks(in: legible)
                $0.selectedAudioTrackID = Self.selectedTrack(in: audible, of: item)
                $0.selectedSubtitleTrackID = Self.selectedTrack(in: legible, of: item)
            }
            if let tracks = self.tracksInUse {
                self.tracksInUse = nil
                if let audio = tracks.audio { self.selectAudioTrack(id: audio) }
                self.selectSubtitleTrack(id: tracks.subtitle)
            }
        }
    }

    /// The track AVFoundation chose for itself.
    private static func selectedTrack(
        in group: AVMediaSelectionGroup?,
        of item: AVPlayerItem
    ) -> String? {
        guard let group,
            let option = item.currentMediaSelection.selectedMediaOption(in: group),
            let index = group.options.firstIndex(of: option)
        else {
            return nil
        }
        return tracks(in: group)[index].id
    }

    private static func tracks(in group: AVMediaSelectionGroup?) -> [PlaybackTrack] {
        guard let group else { return [] }
        return group.options.enumerated().map { index, option in
            PlaybackTrack(
                // `displayName` is not unique -- two "English" tracks are
                // common -- so the index is part of the identity.
                id: "\(index):\(option.displayName)",
                label: option.displayName,
                languageCode: option.extendedLanguageTag,
                isDefault: index == 0,
                isPlayable: true
            )
        }
    }

    private func mediaGroup(_ characteristic: AVMediaCharacteristic) -> AVMediaSelectionGroup? {
        characteristic == .audible ? audibleGroup : legibleGroup
    }

    private func select(
        id: String,
        in characteristic: AVMediaCharacteristic,
        then apply: @escaping (inout PlaybackSnapshot) -> Void
    ) {
        guard let group = mediaGroup(characteristic),
            let index = Int(id.split(separator: ":").first.map(String.init) ?? ""),
            group.options.indices.contains(index)
        else {
            return
        }
        item?.select(group.options[index], in: group)
        update(apply)
    }

    private func update(_ mutate: (inout PlaybackSnapshot) -> Void = { _ in }) {
        let before = snapshot
        mutate(&snapshot)
        snapshot.status = activity.status
        snapshot.hasRenderedFirstFrame = activity.hasRenderedFirstFrame
        if snapshot != before { onSnapshotChange?(snapshot) }
    }
}

/// A file as AVFoundation opens it, with what answers for its server's
/// certificate, which the asset does not keep alive itself.
@MainActor
final class OpenedAsset {
    let asset: AVURLAsset
    private var trust: TrustingResourceLoaderDelegate?

    /// Open `item`. Nothing is read until something is asked of the asset.
    init(_ item: PlaybackItem) {
        asset = AVURLAsset(
            url: item.url,
            options: AVPlayerEngine.assetOptions(headers: item.headers, url: item.url)
        )
        // Only for a pinned host: installing the delegate unconditionally
        // would put every request through our own evaluation, and the point of
        // the trust model is that the platform decides first.
        if !item.trustedFingerprints.isEmpty {
            let delegate = TrustingResourceLoaderDelegate(
                evaluator: CertificateTrustEvaluator(
                    trustedFingerprints: item.trustedFingerprints,
                    pinnedHost: item.pinnedHost
                )
            )
            asset.resourceLoader.setDelegate(delegate, queue: .main)
            trust = delegate
        }
    }
}

/// Lets the engine ask the platform's player view whether it has a picture.
@MainActor
private final class PlayerSurface {
    /// Answers for whichever view shows the player, and "no" before one does.
    var isReadyForDisplay: () -> Bool = { false }
}

/// Applies Beam's trust model to AVFoundation's own loader.
///
/// `shouldWaitForResponseTo` is the only authentication hook `AVAssetResourceLoader`
/// offers, and without it a user-accepted certificate is rejected before the
/// first byte -- which is every self-hosted server on a LAN.
private final class TrustingResourceLoaderDelegate: NSObject, AVAssetResourceLoaderDelegate {
    private let evaluator: CertificateTrustEvaluator

    init(evaluator: CertificateTrustEvaluator) {
        self.evaluator = evaluator
    }

    func resourceLoader(
        _ resourceLoader: AVAssetResourceLoader,
        shouldWaitForResponseTo authenticationChallenge: URLAuthenticationChallenge
    ) -> Bool {
        guard let credential = evaluator.evaluate(authenticationChallenge) else {
            authenticationChallenge.sender?.continueWithoutCredential(for: authenticationChallenge)
            return true
        }
        authenticationChallenge.sender?.use(credential, for: authenticationChallenge)
        return true
    }
}

/// The system player surface, per platform.
///
/// `AVPlayerViewController` and `AVPlayerView` rather than SwiftUI's
/// `VideoPlayer`, because Picture in Picture, AirPlay routing and the full
/// transport bar come from the platform controllers and not from the SwiftUI
/// wrapper.
private struct SystemPlayerView: View {
    let player: AVPlayer
    let surface: PlayerSurface

    var body: some View {
        #if os(iOS)
        IOSPlayerView(player: player, surface: surface).ignoresSafeArea()
        #else
        MacPlayerView(player: player, surface: surface)
        #endif
    }
}

#if os(iOS)
private struct IOSPlayerView: UIViewControllerRepresentable {
    let player: AVPlayer
    let surface: PlayerSurface

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.player = player
        controller.allowsPictureInPicturePlayback = true
        controller.canStartPictureInPictureAutomaticallyFromInline = true
        controller.videoGravity = .resizeAspect
        surface.isReadyForDisplay = { [weak controller] in
            controller?.isReadyForDisplay ?? false
        }
        return controller
    }

    func updateUIViewController(_ controller: AVPlayerViewController, context: Context) {
        if controller.player !== player {
            controller.player = player
        }
    }
}
#else
private struct MacPlayerView: NSViewRepresentable {
    let player: AVPlayer
    let surface: PlayerSurface

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = player
        view.controlsStyle = .floating
        view.allowsPictureInPicturePlayback = true
        view.videoGravity = .resizeAspect
        surface.isReadyForDisplay = { [weak view] in view?.isReadyForDisplay ?? false }
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        if view.player !== player {
            view.player = player
        }
    }
}
#endif
