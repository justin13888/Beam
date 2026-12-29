import AVFoundation
import BeamFFI
import BeamModel
import CoreMedia
import Foundation
import SwiftUI
import os

/// The engine for containers AVFoundation cannot open.
///
/// This exists for one reason. `beam-server` never remuxes (ADR-0004), so an
/// `.mkv` arrives as an `.mkv`, and AVFoundation cannot demux Matroska at all
/// -- not badly, not partially. Every other option was worse: shipping a
/// GPL-licensed player, or telling a large share of a self-hosted library that
/// it will never play.
///
/// What it does **not** do is as important as what it does. It decodes
/// nothing. The core demuxes the container into encoded samples, this wraps
/// them in `CMSampleBuffer`s, and VideoToolbox and Core Audio decode them in
/// hardware exactly as they would for an MP4. Owning the container parsing and
/// nothing else is what keeps the hardware decode path -- which is the entire
/// value proposition of a native client (ADR-0012).
///
/// The costs, stated rather than discovered: no Picture in Picture, no AirPlay
/// and no system transport bar, because those are `AVPlayer` features. That is
/// why `EngineSelector` prefers `AVPlayerEngine` wherever it can open the file.
@MainActor
public final class SampleBufferEngine: PlaybackEngine {
    public private(set) var snapshot = PlaybackSnapshot()
    public var onSnapshotChange: (@MainActor (PlaybackSnapshot) -> Void)?
    public var bufferGoal: BufferGoal? {
        didSet { applyBufferGoal() }
    }
    /// Where the opening of a file may have been read already.
    public var nextFile: NextFile?

    private let synchronizer = AVSampleBufferRenderSynchronizer()
    // The renderer belongs to the display layer rather than standing alone:
    // `AVSampleBufferVideoRenderer` is how a layer's pipeline is addressed, so
    // the layer has to exist first and the same layer has to be the one the
    // SwiftUI view hosts. Creating a renderer separately would enqueue frames
    // into a pipeline nothing is displaying.
    private let displayLayer = AVSampleBufferDisplayLayer()
    private var videoRenderer: AVSampleBufferVideoRenderer { displayLayer.sampleBufferRenderer }
    private var audioRenderer: AVSampleBufferAudioRenderer?

    private let demuxQueue = DispatchQueue(label: "net.justinchung.beam.demux", qos: .userInitiated)
    private var pump: DemuxPump?
    private var tracks: [ExtractorTrack] = []
    private var videoTrack: ExtractorTrack?
    private var audioTrack: ExtractorTrack?
    private var subtitleTrack: ExtractorTrack?
    private var videoFormat: CMFormatDescription?
    private var audioFormat: CMFormatDescription?
    private var subtitleCues: [SubtitleCue] = []
    private var ticker: Task<Void, Never>?
    private var activity = PlaybackActivity()
    /// What the item is read through, unless it is on this device.
    private var remote: BufferedByteSource?
    private var frames: FrameCount?
    /// Counts loads and seeks, so work that finishes after a later one began
    /// can tell.
    private var generation = 0

    /// An engine with nothing loaded.
    public init() {
        displayLayer.videoGravity = .resizeAspect
        synchronizer.addRenderer(videoRenderer)
    }

    deinit {
        ticker?.cancel()
        remote?.close()
    }

    public func stats() -> PlaybackStats {
        countFrames()
        var stats = PlaybackStats()
        stats.videoCodec = videoTrack?.codecId
        stats.audioCodec = audioTrack?.codecId
        if let videoTrack, videoTrack.width > 0, videoTrack.height > 0 {
            stats.width = Int(videoTrack.width)
            stats.height = Int(videoTrack.height)
        }
        stats.droppedFrames = frames?.dropped
        stats.totalFrames = frames?.total
        stats.connectionBitsPerSecond = remote?.bitsPerSecond
        return stats
    }

    /// Ask the renderer for its counts, which it answers in its own time: the
    /// next reading has them.
    private func countFrames() {
        guard pump != nil else { return }
        let opened = pump
        // Not on the main actor, wherever the renderer calls it from.
        videoRenderer.loadVideoPerformanceMetrics { @Sendable [weak self] metrics in
            guard let metrics else { return }
            let count = FrameCount(
                dropped: metrics.numberOfDroppedFrames,
                total: metrics.totalNumberOfFrames
            )
            Task { @MainActor [weak self] in
                guard let self, self.pump === opened else { return }
                self.frames = count
            }
        }
    }

    public func makeVideoView() -> AnyView {
        AnyView(SampleBufferVideoView(displayLayer: displayLayer))
    }

    public func load(_ item: PlaybackItem) async throws {
        detach()
        snapshot = PlaybackSnapshot()
        activity.load(at: item.startPositionSeconds)
        update { $0.position = item.startPositionSeconds }
        let current = generation
        let remote = item.url.isFileURL ? nil : follow(item)

        // Opening reads the length and then the header, which is network I/O
        // on a blocking byte source. Off the main actor, always.
        let opening: Result<OpenedFile, any Error> = await withCheckedContinuation { continuation in
            demuxQueue.async {
                continuation.resume(returning: Result { try OpenedFile(item, over: remote) })
            }
        }
        // Another item was opened, or this one was stopped.
        guard current == generation else { return }
        let opened: OpenedFile
        do {
            opened = try opening.get()
        } catch {
            // Given up on while it was opening, for a reason of its own.
            if case .failed(let failure) = activity.status { throw failure }
            activity.fail(PlaybackFailure.from(error))
            update()
            throw error
        }

        tracks = opened.tracks
        videoTrack = Self.bestVideoTrack(in: tracks)
        audioTrack = Self.bestAudioTrack(in: tracks, preferring: nil)
        subtitleTrack = nil

        guard let videoTrack, let format = SampleBufferFormats.videoFormat(for: videoTrack) else {
            let failure = PlaybackFailure(message: Self.unsupportedVideoDetail(for: tracks))
            activity.fail(failure)
            update()
            throw failure
        }
        videoFormat = format

        if let audioTrack {
            audioFormat = SampleBufferFormats.audioFormat(for: audioTrack)
            if audioFormat != nil { replaceAudioRenderer() }
        }
        pump = opened.pump

        activity.becameReady()
        update {
            $0.duration = opened.duration
            $0.audioTracks = Self.playbackTracks(from: self.tracks, kind: .audio)
            $0.subtitleTracks = Self.playbackTracks(from: self.tracks, kind: .subtitle)
            $0.selectedAudioTrackID = self.audioTrack.map { String($0.number) }
            $0.isSeekable = true
        }

        await seek(to: item.startPositionSeconds)
        guard pump === opened.pump else { return }
        applyBufferGoal()
        startTicking()
    }

    /// Read `item` from its server, from what has been read of it already where
    /// it has.
    private func follow(_ item: PlaybackItem) -> BufferedByteSource {
        let remote = nextFile?.takeSource(for: item.url) ?? BufferedByteSource.over(item)
        self.remote = remote
        // Only what is asked for while the file is opened, which takes a few
        // places far apart.
        remote.readAhead(0)
        remote.onStateChange { [weak self] in
            Task { @MainActor [weak self] in self?.readingChanged() }
        }
        // What failed ahead of time is worth another try now.
        remote.retry()
        return remote
    }

    private func readingChanged() {
        guard let remote, !activity.status.isOver else { return }
        update { $0.reading = remote.state }
    }

    /// The renderers take only a moment of film, so the goal is for the bytes
    /// behind them.
    private func applyBufferGoal() {
        guard let remote, let bufferGoal, pump != nil, let held = remote.held else { return }
        var bytes = bufferGoal.aheadBytes
        if let duration = snapshot.duration, duration > 0 {
            let wanted = Double(held.total) / duration * Double(bufferGoal.aheadMs) / 1000
            bytes = min(bytes, UInt64(wanted))
        }
        remote.readAhead(bytes)
    }

    /// How much film follows `position`: what the renderers were given, up to
    /// `fedThrough`, and what has been read but not demuxed.
    private func bufferedAhead(of position: Double, fedThrough: Double?) -> Double {
        let fed = max(0, (fedThrough ?? position) - position)
        guard let duration = snapshot.duration, duration > 0 else { return fed }
        let left = max(0, duration - position)
        guard let remote else { return left }
        guard let held = remote.held else { return fed }
        if held.isRest { return left }
        return min(left, fed + Double(held.bytes) / Double(held.total) * duration)
    }

    public func play() {
        activity.play()
        tick()
    }

    public func pause() {
        activity.pause()
        synchronizer.rate = 0
        update()
    }

    public func seek(to seconds: Double) async {
        guard let pump else { return }
        generation += 1
        let current = generation
        let target = max(0, seconds)

        activity.beginSeek(to: target)
        activity.clock(isRunning: false)
        synchronizer.rate = 0
        videoRenderer.stopRequestingMediaData()
        audioRenderer?.stopRequestingMediaData()
        update { $0.position = target }

        let selected = selectedTrackNumbers()
        let video = RendererBox(videoRenderer)
        let audio = audioRenderer.map(RendererBox.init)
        let landed: Double? = await withCheckedContinuation { continuation in
            demuxQueue.async {
                // Here rather than before: a feed under way on this queue would
                // otherwise add a frame of the old position after the flush.
                video.value.flush()
                audio?.value.flush()
                continuation.resume(returning: pump.seek(to: target, selecting: selected))
            }
        }
        // The item was replaced, and its activity with it.
        guard pump === self.pump else { return }

        // The extractor lands on the keyframe at or before the request, so the
        // timeline is set to where it actually landed rather than to what was
        // asked for. Setting it to the request would make every subsequent
        // position report drift by the gap between them.
        let position = landed ?? target
        activity.endSeek(at: position)
        // A later seek has already moved on from here.
        guard current == generation else { return }
        subtitleCues = []
        synchronizer.setRate(0, time: CMTime(seconds: position, preferredTimescale: 600))
        update {
            $0.position = position
            $0.activeSubtitleText = nil
        }
        startFeeding()
    }

    public func selectAudioTrack(id: String) {
        guard let number = UInt64(id),
            let track = tracks.first(where: { $0.number == number }),
            let format = SampleBufferFormats.audioFormat(for: track)
        else {
            return
        }

        audioTrack = track
        audioFormat = format

        replaceAudioRenderer()
        update { $0.selectedAudioTrackID = id }

        // The extractor yields nothing for a track it was not told to read, and
        // the new renderer asks for nothing until it is fed. Seeking does both.
        Task { await self.seek(to: self.snapshot.position) }
    }

    /// Put a fresh renderer in place for the chosen audio track.
    private func replaceAudioRenderer() {
        // The old renderer stops being asked for data as well as being
        // removed: `requestMediaDataWhenReady` outlives `removeRenderer`, and a
        // block still pulling the previous track's samples would race the new
        // one for the pump and drain audio the new renderer needs.
        removeAudioRenderer()
        let renderer = AVSampleBufferAudioRenderer()
        synchronizer.addRenderer(renderer)
        audioRenderer = renderer
    }

    private func removeAudioRenderer() {
        guard let audioRenderer else { return }
        audioRenderer.stopRequestingMediaData()
        audioRenderer.flush()
        synchronizer.removeRenderer(audioRenderer, at: synchronizer.currentTime())
        self.audioRenderer = nil
    }

    public func selectSubtitleTrack(id: String?) {
        guard let id, let number = UInt64(id),
            let track = tracks.first(where: { $0.number == number })
        else {
            subtitleTrack = nil
            subtitleCues = []
            update {
                $0.selectedSubtitleTrackID = nil
                $0.activeSubtitleText = nil
            }
            return
        }

        subtitleTrack = track
        subtitleCues = []
        update { $0.selectedSubtitleTrackID = id }

        // Track selection is the extractor's, not just ours: an unselected
        // track yields no samples at all, so a subtitle chosen mid-playback
        // has to be re-selected there before any cue can arrive.
        Task { await self.seek(to: self.snapshot.position) }
    }

    public func retry() {
        guard let remote else { return }
        remote.retry()
        readingChanged()
    }

    public func giveUp(_ failure: PlaybackFailure) {
        activity.fail(failure)
        synchronizer.rate = 0
        remote?.close()
        update()
    }

    public func stop() {
        detach()
        activity = PlaybackActivity()
        update()
    }

    /// Let go of the item, keeping the layer its picture is shown in.
    private func detach() {
        generation += 1
        ticker?.cancel()
        ticker = nil
        synchronizer.rate = 0
        videoRenderer.stopRequestingMediaData()
        videoRenderer.flush()
        removeAudioRenderer()
        pump = nil
        remote?.close()
        remote = nil
        frames = nil
        tracks = []
        videoTrack = nil
        audioTrack = nil
        subtitleTrack = nil
        videoFormat = nil
        audioFormat = nil
        subtitleCues = []
    }

    // MARK: - Feeding

    /// Install the `requestMediaDataWhenReady` loops that pull from the pump.
    ///
    /// After every seek, which removes them. Each also removes itself once
    /// there is nothing left to give: a renderer that is ready and gets nothing
    /// asks again at once, for as long as it is let.
    private func startFeeding() {
        guard let pump, let videoTrack, let videoFormat else { return }
        feed(
            videoRenderer, track: videoTrack.number, format: videoFormat, from: pump, isVideo: true)
        if let audioRenderer, let audioFormat, let audioTrack {
            feed(
                audioRenderer,
                track: audioTrack.number,
                format: audioFormat,
                from: pump,
                isVideo: false
            )
        }
    }

    private func feed(
        _ renderer: any AVQueuedSampleBufferRendering,
        track: UInt64,
        format: CMFormatDescription,
        from pump: DemuxPump,
        isVideo: Bool
    ) {
        let renderer = RendererBox(renderer)
        renderer.value.requestMediaDataWhenReady(on: demuxQueue) {
            if isVideo { pump.setVideoSatisfied(false) }
            while renderer.value.isReadyForMoreMediaData {
                switch pump.next(track: track) {
                case .sample(let sample):
                    guard let buffer = Self.makeSampleBuffer(from: sample, format: format) else {
                        continue
                    }
                    renderer.value.enqueue(buffer)
                    pump.fed(
                        through: sample.ptsSeconds + (sample.durationSeconds ?? 0),
                        isVideo: isVideo
                    )
                case .starved:
                    if isVideo { pump.setVideoSatisfied(true) }
                    return
                case .exhausted:
                    renderer.value.stopRequestingMediaData()
                    return
                }
            }
            if isVideo { pump.setVideoSatisfied(true) }
        }
    }

    /// Look at the clock several times a second for as long as an item is open.
    ///
    /// A task rather than the synchronizer's own time observer, which stops
    /// with the clock -- and a clock held for want of data has to be looked at
    /// to be started again.
    private func startTicking() {
        ticker?.cancel()
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                self?.tick()
                try? await Task.sleep(for: .milliseconds(200))
            }
        }
    }

    private func tick() {
        guard let pump, !activity.isSeeking, !activity.status.isOver else {
            update()
            return
        }
        let progress = pump.progress
        let seconds = synchronizer.currentTime().seconds

        if !progress.canFeedMore, seconds >= (progress.fedThrough ?? 0) - 0.05 {
            // Everything read has been shown.
            synchronizer.rate = 0
            if let failure = progress.failure { activity.fail(failure) } else { activity.end() }
        } else if activity.wantsToPlay {
            let mayRun = progress.allowsRunning(at: seconds, isRunning: activity.isFlowing)
            if mayRun != activity.isFlowing {
                synchronizer.rate = mayRun ? 1 : 0
                activity.clock(isRunning: mayRun)
            }
        }
        activity.observe(position: seconds)
        if displayLayer.isReadyForDisplay { activity.showedPicture() }

        drainSubtitles()
        let ahead = bufferedAhead(of: seconds, fedThrough: progress.fedThrough)
        update {
            $0.position = seconds
            $0.bufferedAhead = ahead
            $0.activeSubtitleText = self.subtitleCues.first { $0.contains(seconds) }?.text
        }
    }

    /// Turn whatever subtitle samples the pump has buffered into cues.
    ///
    /// Subtitles are pulled here rather than through their own
    /// `requestMediaDataWhenReady` loop because there is no renderer for them
    /// -- text cues are drawn by SwiftUI over the video. The pump buffers them
    /// as a side effect of feeding video and audio, so this only has to take
    /// what has already arrived and never blocks on a read.
    ///
    /// Cues are kept only around the current position: a three-hour film with
    /// styled subtitles is tens of thousands of lines, and holding them all
    /// would be a steadily growing array for no benefit.
    private func drainSubtitles() {
        guard let pump, let subtitleTrack else { return }
        let format = subtitleTrack.subtitleFormat
        var added: [SubtitleCue] = []
        while let sample = pump.buffered(track: subtitleTrack.number) {
            if let cue = SubtitleCue.from(sample: sample, format: format) {
                added.append(cue)
            }
        }
        guard !added.isEmpty else { return }

        let position = snapshot.position
        subtitleCues.append(contentsOf: added)
        subtitleCues.removeAll { $0.end < position - 5 }
    }

    private func selectedTrackNumbers() -> [UInt64] {
        [videoTrack?.number, audioTrack?.number, subtitleTrack?.number].compactMap { $0 }
    }

    private func update(_ mutate: (inout PlaybackSnapshot) -> Void = { _ in }) {
        let before = snapshot
        mutate(&snapshot)
        snapshot.status = activity.status
        snapshot.hasRenderedFirstFrame = activity.hasRenderedFirstFrame
        if snapshot != before { onSnapshotChange?(snapshot) }
    }

    // MARK: - Track choice and buffer construction

    nonisolated static func bestVideoTrack(in tracks: [ExtractorTrack]) -> ExtractorTrack? {
        let video = tracks.filter { $0.kind == .video }
        // A default-flagged track wins, then the first: Matroska permits
        // several video tracks and the flag is the muxer telling us which one
        // is the film rather than, say, a thumbnail track.
        return video.first(where: \.isDefault) ?? video.first
    }

    nonisolated static func bestAudioTrack(
        in tracks: [ExtractorTrack],
        preferring languages: [String]?
    ) -> ExtractorTrack? {
        let playable = tracks.filter { track in
            track.kind == .audio && SampleBufferFormats.audioFormat(for: track) != nil
        }
        if let languages {
            for language in languages {
                if let match = playable.first(where: { $0.language?.hasPrefix(language) == true }) {
                    return match
                }
            }
        }
        return playable.first(where: \.isDefault) ?? playable.first
    }

    nonisolated static func playbackTracks(
        from tracks: [ExtractorTrack], kind: TrackKind
    ) -> [PlaybackTrack] {
        tracks.filter { $0.kind == kind }.map { track in
            PlaybackTrack(
                id: String(track.number),
                label: Self.label(for: track),
                languageCode: track.language,
                isDefault: track.isDefault,
                isPlayable: Self.isPlayable(track)
            )
        }
    }

    /// Whether this engine can actually render a track.
    ///
    /// Reported rather than filtered, for the same reason `capability::select`
    /// returns rejected sources with their reason: "this track has no decoder
    /// on Apple platforms" is a permanent fact worth telling someone, and a
    /// menu that silently omits the DTS track looks like a bug.
    nonisolated static func isPlayable(_ track: ExtractorTrack) -> Bool {
        switch track.kind {
        case .audio: SampleBufferFormats.audioFormat(for: track) != nil
        case .subtitle: SubtitleCue.isRenderable(track)
        case .video: SampleBufferFormats.videoFormat(for: track) != nil
        case .other: false
        }
    }

    nonisolated static func label(for track: ExtractorTrack) -> String {
        var parts: [String] = []
        if let name = track.name, !name.isEmpty {
            parts.append(name)
        } else if let language = track.language,
            let localized = Locale.current.localizedString(forLanguageCode: language)
        {
            parts.append(localized)
        } else {
            parts.append("Track \(track.number)")
        }

        if track.kind == .audio, track.channels > 0 {
            parts.append(channelLayout(track.channels))
        }
        if track.isForced {
            parts.append("Forced")
        }
        if !isPlayable(track) {
            parts.append("unsupported")
        }
        return parts.joined(separator: " - ")
    }

    private nonisolated static func channelLayout(_ channels: UInt16) -> String {
        switch channels {
        case 1: "Mono"
        case 2: "Stereo"
        case 6: "5.1"
        case 8: "7.1"
        default: "\(channels) ch"
        }
    }

    /// A detail explaining why no video track could be played.
    nonisolated static func unsupportedVideoDetail(for tracks: [ExtractorTrack]) -> String {
        guard let video = tracks.first(where: { $0.kind == .video }) else {
            return "This file has no video track."
        }
        let codec = video.codecId
        return "This device cannot play \(codec) in this container."
    }

    /// Wrap an encoded sample so a renderer can take it.
    ///
    /// Matroska stores AVC and HEVC in the length-prefixed form CoreMedia
    /// wants, so no Annex-B conversion is needed -- the bytes go across as
    /// they came out of the container.
    nonisolated static func makeSampleBuffer(
        from sample: EncodedSample,
        format: CMFormatDescription
    ) -> CMSampleBuffer? {
        var blockBuffer: CMBlockBuffer?
        var data = sample.data

        let status = data.withUnsafeMutableBytes { raw -> OSStatus in
            CMBlockBufferCreateWithMemoryBlock(
                allocator: kCFAllocatorDefault,
                memoryBlock: raw.baseAddress,
                blockLength: raw.count,
                // `kCFAllocatorNull` because the bytes belong to `data`, whose
                // lifetime ends with this call. They are copied immediately
                // below; handing ownership over would free memory the sample
                // buffer still points at.
                blockAllocator: kCFAllocatorNull,
                customBlockSource: nil,
                offsetToData: 0,
                dataLength: raw.count,
                flags: 0,
                blockBufferOut: &blockBuffer
            )
        }
        guard status == kCMBlockBufferNoErr, let blockBuffer else { return nil }

        var copied: CMBlockBuffer?
        guard
            CMBlockBufferCreateContiguous(
                allocator: kCFAllocatorDefault,
                sourceBuffer: blockBuffer,
                blockAllocator: kCFAllocatorDefault,
                customBlockSource: nil,
                offsetToData: 0,
                dataLength: 0,
                flags: kCMBlockBufferAlwaysCopyDataFlag,
                blockBufferOut: &copied
            ) == kCMBlockBufferNoErr, let copied
        else {
            return nil
        }

        var timing = CMSampleTimingInfo(
            duration: sample.durationSeconds.map {
                CMTime(seconds: $0, preferredTimescale: 600)
            } ?? .invalid,
            presentationTimeStamp: CMTime(seconds: sample.ptsSeconds, preferredTimescale: 600),
            // No decode timestamp: Matroska stores presentation order, and
            // declaring a DTS equal to the PTS would misreport B-frame
            // ordering. `.invalid` lets the decoder reorder for itself.
            decodeTimeStamp: .invalid
        )
        var size = sample.data.count

        var buffer: CMSampleBuffer?
        guard
            CMSampleBufferCreateReady(
                allocator: kCFAllocatorDefault,
                dataBuffer: copied,
                formatDescription: format,
                sampleCount: 1,
                sampleTimingEntryCount: 1,
                sampleTimingArray: &timing,
                sampleSizeEntryCount: 1,
                sampleSizeArray: &size,
                sampleBufferOut: &buffer
            ) == noErr, let buffer
        else {
            return nil
        }

        if !sample.isKeyframe {
            Self.markAsNonKeyframe(buffer)
        }
        return buffer
    }

    /// Tell the decoder this sample is not a random-access point.
    ///
    /// Without it the decoder may try to start on a P-frame after a flush and
    /// emit a corrupt picture instead of waiting for the next keyframe.
    private nonisolated static func markAsNonKeyframe(_ buffer: CMSampleBuffer) {
        guard
            let attachments = CMSampleBufferGetSampleAttachmentsArray(
                buffer,
                createIfNecessary: true
            )
        else {
            return
        }
        let first = unsafeBitCast(
            CFArrayGetValueAtIndex(attachments, 0),
            to: CFMutableDictionary.self
        )
        CFDictionarySetValue(
            first,
            Unmanaged.passUnretained(kCMSampleAttachmentKey_NotSync).toOpaque(),
            Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
        )
    }
}

/// Carries a renderer into its own `requestMediaDataWhenReady` callback.
///
/// The renderers are not `Sendable`, and the compiler is right to say so in
/// general. It is safe here for a specific documented reason:
/// `requestMediaDataWhenReady(on:using:)` serialises every invocation of the
/// block onto the queue it is given, and `enqueue` and `isReadyForMoreMediaData`
/// are the operations that block is for. The renderer is therefore touched from
/// exactly one queue, which is what `Sendable` would have been asserting.
///
/// The box exists so that assertion is written down once, next to its reason,
/// rather than as a `@preconcurrency import` that would silence every
/// concurrency diagnostic AVFoundation can produce.
private final class RendererBox<Renderer>: @unchecked Sendable {
    let value: Renderer

    init(_ value: Renderer) {
        self.value = value
    }
}

/// How many frames a renderer was given, and how many it could not show.
private struct FrameCount: Sendable {
    let dropped: Int
    let total: Int
}

/// Times what another source fetches over the network.
final class MeteredByteSource: ByteSource, @unchecked Sendable {
    private let source: any ByteSource
    private let now: @Sendable () -> Double
    private let latest = OSAllocatedUnfairLock<Double?>(initialState: nil)

    /// Time `source` by `now`, in seconds on a clock that only moves forwards.
    init(
        _ source: any ByteSource,
        now: @escaping @Sendable () -> Double = { ProcessInfo.processInfo.systemUptime }
    ) {
        self.source = source
        self.now = now
    }

    /// What the connection delivered over the latest read, its round trip
    /// included; `nil` before the first.
    var bitsPerSecond: Double? { latest.withLock { $0 } }

    func len() -> UInt64 { source.len() }

    func readAt(offset: UInt64, length: UInt32) throws -> Data {
        let began = now()
        let data = try source.readAt(offset: offset, length: length)
        let seconds = now() - began
        if seconds > 0, !data.isEmpty {
            let speed = Double(data.count) * 8 / seconds
            latest.withLock { $0 = speed }
        }
        return data
    }
}

/// A file whose header has been read.
private struct OpenedFile: Sendable {
    let pump: DemuxPump
    let tracks: [ExtractorTrack]
    let duration: Double?

    /// Open `item`, read over `remote` unless it is on this device, blocking
    /// until its header has arrived.
    init(_ item: PlaybackItem, over remote: BufferedByteSource?) throws {
        let source: any ByteSource
        if let remote { source = remote } else { source = try FileByteSource(url: item.url) }
        let describe: @Sendable (any Error) -> PlaybackFailure = { _ in
            remote?.lastingFailure ?? PlaybackFailure(message: "This file could not be read.")
        }
        do {
            let extractor = try MatroskaExtractor.open(source: source)
            tracks = extractor.tracks()
            duration = extractor.durationSeconds()
            pump = DemuxPump(extractor: extractor, describe: describe)
        } catch {
            throw describe(error)
        }
    }
}

/// Hosts the engine's `AVSampleBufferDisplayLayer` in SwiftUI.
///
/// The engine's layer, not a new one: the renderer frames are enqueued into
/// belongs to that specific layer, and hosting a different one would show
/// nothing while playback appeared to proceed.
private struct SampleBufferVideoView: View {
    let displayLayer: AVSampleBufferDisplayLayer

    var body: some View {
        #if os(iOS)
        IOSSampleBufferView(displayLayer: displayLayer).ignoresSafeArea()
        #else
        MacSampleBufferView(displayLayer: displayLayer)
        #endif
    }
}

#if os(iOS)
import UIKit

private struct IOSSampleBufferView: UIViewRepresentable {
    let displayLayer: AVSampleBufferDisplayLayer

    func makeUIView(context: Context) -> SampleBufferHostView {
        SampleBufferHostView(displayLayer: displayLayer)
    }

    func updateUIView(_ view: SampleBufferHostView, context: Context) {}
}

final class SampleBufferHostView: UIView {
    private let displayLayer: AVSampleBufferDisplayLayer

    init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
        super.init(frame: .zero)
        layer.addSublayer(displayLayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not supported")
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        // No implicit animation: the layer is resized on rotation, and an
        // animated bounds change makes the picture visibly stretch first.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        displayLayer.frame = bounds
        CATransaction.commit()
    }
}
#else
import AppKit

private struct MacSampleBufferView: NSViewRepresentable {
    let displayLayer: AVSampleBufferDisplayLayer

    func makeNSView(context: Context) -> SampleBufferHostView {
        SampleBufferHostView(displayLayer: displayLayer)
    }

    func updateNSView(_ view: SampleBufferHostView, context: Context) {}
}

final class SampleBufferHostView: NSView {
    private let displayLayer: AVSampleBufferDisplayLayer

    init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(displayLayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("not supported")
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        displayLayer.frame = bounds
        CATransaction.commit()
    }
}
#endif
