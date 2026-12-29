import BeamFFI
import BeamModel
import BeamPlayback
import BeamTesting
import Foundation
import Testing

@testable import BeamPlayer

/// The player screen's behaviour, with no decoder behind it.
@MainActor
@Suite("Player model")
struct PlayerModelTests {
    private let engine = FakePlaybackEngine()
    private let playback = FakePlaybackRepository()
    private let catalog = FakeCatalogRepository()
    private let telemetry = FakeTelemetryRepository()
    private let stalls = ScriptedStalls()
    private let app = App()

    /// What the test decides about the app around the player.
    @MainActor
    private final class App {
        var now: UInt64 = 0
        var kinds: [PlaybackEngineKind] = []
        var downloads: [String: URL] = [:]
        var subtitlesRead: [URL] = []

        func read(_ address: URL) { subtitlesRead.append(address) }
    }

    private static let movie = PlaybackRequest(
        fileId: "file-1",
        mediaId: "movie-1",
        title: "The Third Man"
    )

    private func makeModel(
        _ request: PlaybackRequest = movie,
        isSourcePinned: Bool = false,
        autoplay: Bool = true,
        cues: [SubtitleCue]? = nil
    ) -> PlayerModel {
        PlayerModel(
            request: request,
            services: PlayerServices(
                playback: playback,
                catalog: catalog,
                telemetry: telemetry,
                network: FakeNetwork(),
                makeEngine: { [app, engine] kind in
                    app.kinds.append(kind)
                    return engine
                },
                downloadedFile: { [app] in app.downloads[$0] },
                loadSubtitles: { [app] address, _ in
                    await app.read(address)
                    guard let cues else { throw URLError(.badServerResponse) }
                    return cues
                },
                stalls: stalls,
                now: { [app] in app.now }
            ),
            isSourcePinned: isSourcePinned,
            autoplayNextEpisode: autoplay
        )
    }

    /// A model playing `request`, with its first frame on screen.
    private func playing(
        _ request: PlaybackRequest = movie,
        isSourcePinned: Bool = false,
        cues: [SubtitleCue]? = nil
    ) async -> PlayerModel {
        let model = makeModel(request, isSourcePinned: isSourcePinned, cues: cues)
        await model.start()
        engine.simulate { $0.hasRenderedFirstFrame = true }
        return model
    }

    // MARK: - Opening

    @Test("starting loads the plan's file with its credential and begins playing")
    func startPlays() async throws {
        let model = await playing()

        let item = try #require(engine.loaded.first)
        #expect(engine.loaded.count == 1)
        #expect(item.url.path() == "/v1/files/file-1/stream")
        #expect(item.headers == ["Cookie": "beam_session=opaque"])
        #expect(model.snapshot.status == .playing)
        #expect(playback.plannedFiles().map(\.titleId) == ["movie-1"])
    }

    @Test("an episode's sources are asked for by the episode, not its show")
    func episodesAreAskedForByTheirOwnId() async {
        _ = await playing(
            PlaybackRequest(
                fileId: "file-1",
                mediaId: "show-1",
                episodeId: "episode-1",
                title: "Pole to Pole"
            )
        )

        #expect(playback.plannedFiles().map(\.titleId) == ["episode-1"])
    }

    @Test("a resume position is handed to the engine, not applied afterwards")
    func resumePosition() async {
        // Seeking after load would show the opening frames before jumping,
        // which is what a viewer resuming an hour in should never see.
        let model = await playing(
            PlaybackRequest(fileId: "file-1", title: "The Third Man", startPositionSeconds: 1200)
        )

        #expect(engine.loaded.first?.startPositionSeconds == 1200)
        #expect(model.snapshot.position == 1200)
    }

    @Test("the container the server names decides the engine")
    func matroskaGoesToTheDemuxingEngine() async {
        playback.setSources([Fixtures.source(fileId: "file-1", container: "mkv")], for: "movie-1")

        let model = await playing()

        #expect(app.kinds == [.sampleBuffer])
        #expect(model.engineKind == .sampleBuffer)
    }

    @Test("a load failure is shown rather than leaving a blank player")
    func loadFailureIsSurfaced() async {
        let failure = PlaybackFailure(message: "This device cannot play V_MS/VFW/FOURCC.")
        engine.loadFailure = failure

        let model = makeModel()
        await model.start()

        #expect(model.snapshot.status == .failed(failure))
        await model.stop()
        #expect(playback.reports().isEmpty, "a file that never opened has no place to report")
    }

    // MARK: - Downloads

    @Test("a downloaded file plays from disk, and with no server at all")
    func downloadPlaysOffline() async throws {
        let file = FileManager.default.temporaryDirectory
            .appending(path: "beam-player-\(UUID().uuidString)")
        try Data([0x1A, 0x45, 0xDF, 0xA3, 0x00]).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        app.downloads["file-1"] = file
        playback.fail(with: BeamFailure(message: "Sign in to continue."))

        let model = await playing()

        #expect(engine.loaded.map(\.url) == [file])
        #expect(engine.loaded.first?.headers.isEmpty == true)
        #expect(app.kinds == [.sampleBuffer], "a Matroska download needs the demuxing engine")
        #expect(model.snapshot.status == .playing)
    }

    /// A film in two parts, the second with three subtitle files, of which the
    /// ones named by `ids` are downloaded.
    private func downloadedFilm(
        holding ids: [String] = ["part-1", "part-2", "plain", "styled"]
    ) -> PlaybackPlan {
        for id in ids {
            app.downloads[id] = URL(filePath: "/downloads/\(id)")
        }
        engine.duration = 3000
        let subtitles = [("plain", "subrip"), ("styled", "ass"), ("missing", "subrip")]
        return Fixtures.plan(parts: [
            Fixtures.part(fileId: "part-1"),
            Fixtures.part(
                fileId: "part-2",
                sidecarSubtitles: subtitles.map {
                    Fixtures.sidecarSubtitle(sidecarId: $0.0, codec: $0.1, webvttUrl: nil)
                }
            ),
        ])
    }

    @Test(
        "a downloaded film plays every part with its subtitles, offline and signed out",
        arguments: [true, false])
    func downloadedFilmPlaysWhole(isSignedIn: Bool) async throws {
        let plan = downloadedFilm()
        if isSignedIn {
            // The server is out of reach, so the core plans from its record.
            playback.setPlan(plan, for: "part-1")
        } else {
            playback.fail(with: BeamFailure(message: "Your session has expired."))
            playback.setDownloadedPlan(plan, for: "part-1")
        }
        let model = await playing(
            Self.part("part-1"),
            cues: [SubtitleCue(start: 10, end: 12, text: "Harry Lime")]
        )
        #expect(model.snapshot.duration == 6000)

        engine.simulate { $0.status = .ended }
        await model.pendingWork?.value
        #expect(engine.loaded.map(\.url.path) == ["/downloads/part-1", "/downloads/part-2"])

        let tracks = model.snapshot.subtitleTracks
        // What the signed-in plan could not fetch is listed; with no session
        // there is nothing to fetch it with.
        #expect(tracks.map(\.isPlayable) == (isSignedIn ? [true, false, false] : [true, false]))
        #expect(tracks[1].label.hasSuffix("unsupported"))
        model.selectSubtitleTrack(id: tracks[0].id)
        await model.pendingWork?.value
        engine.simulate { $0.position = 11 }
        #expect(app.subtitlesRead.map(\.path) == ["/downloads/plain"])
        #expect(model.snapshot.activeSubtitleText == "Harry Lime")
    }

    @Test("while a part is not downloaded, a signed-out viewer plays the one that is")
    func incompleteDownloadPlaysAlone() async {
        let plan = downloadedFilm(holding: ["part-1"])
        playback.fail(with: BeamFailure(message: "Your session has expired."))
        playback.setDownloadedPlan(plan, for: "part-1")

        let model = await playing(Self.part("part-1"))

        #expect(engine.loaded.map(\.url.path) == ["/downloads/part-1"])
        #expect(model.partLabel == nil)
        #expect(model.snapshot.status == .playing)
    }

    // MARK: - Transport and progress

    @Test("pausing reports the position immediately rather than waiting for the sampler")
    func pauseForcesAReport() async {
        // The sampler would lose up to an interval of a pause, which is the
        // difference between resuming where someone stopped and resuming
        // before it.
        let model = await playing()
        engine.simulate { $0.position = 640 }

        model.pause()

        // Sent by two tasks, which finish in either order.
        await eventually {
            playback.reports().contains { $0.position == 640 && $0.forced }
                && telemetry.flushCount() > 0
        }
        await settle()
        #expect(telemetry.flushCount() == 1)
    }

    @Test("a pause by the system's own controls reports too")
    func systemPauseForcesAReport() async {
        let model = await playing()

        engine.simulate {
            $0.position = 640
            $0.status = .paused
        }

        await eventually { playback.reports().contains { $0.position == 640 && $0.forced } }
        #expect(!model.isPlaying)
    }

    @Test("skipping never runs past either end of the item")
    func skipIsClamped() async {
        engine.duration = 100
        let model = await playing()

        model.skip(by: -30)
        await model.pendingWork?.value
        #expect(model.snapshot.position == 0)

        engine.simulate { $0.position = 95 }
        model.skip(by: 30)
        await model.pendingWork?.value
        #expect(model.snapshot.position == 100)
    }

    @Test("leaving the screen reports the position and sends what is waiting")
    func backgroundingReports() async {
        let model = await playing()
        engine.simulate { $0.position = 75 }

        model.enteredBackground()

        await eventually { playback.reports().contains { $0.position == 75 && $0.forced } }
        await eventually { telemetry.flushCount() == 1 }
    }

    @Test("stopping reports a final position and tears the engine down")
    func stopFlushesAndTearsDown() async {
        let model = await playing()
        engine.simulate { $0.position = 42 }

        await model.stop()

        #expect(engine.didStop)
        #expect(playback.reports().contains { $0.position == 42 && $0.forced })
        await eventually { telemetry.flushCount() == 1 }
    }

    // MARK: - Up next

    private static let episode = PlaybackRequest(
        fileId: "file-1",
        mediaId: "show-1",
        episodeId: "episode-1",
        title: "Pole to Pole"
    )

    @Test("up next is offered near the end, and not before")
    func upNextTiming() async {
        engine.duration = 600
        catalog.setUpNext(Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"))
        let model = await playing(Self.episode)

        engine.simulate { $0.position = 300 }
        #expect(!model.shouldOfferUpNext, "offered halfway through")

        engine.simulate { $0.position = 590 }
        #expect(model.shouldOfferUpNext)
    }

    @Test("up next is not resolved when autoplay is off")
    func autoplayRespected() async {
        catalog.setUpNext(Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"))
        let model = makeModel(Self.episode, autoplay: false)

        await model.start()

        #expect(model.upNext == nil)
    }

    // MARK: - A film in two parts

    /// Two parts of 3000 seconds, on whichever engine `container` needs.
    private func twoParts(container: String, startPartIndex: UInt32 = 0) {
        let plan = Fixtures.plan(
            parts: ["part-1", "part-2"].map { Fixtures.part(fileId: $0, durationSecs: 3000) },
            startPartIndex: startPartIndex
        )
        playback.setPlan(plan, for: "part-1")
        playback.setPlan(plan, for: "part-2")
        playback.setSources(
            ["part-1", "part-2"].map { Fixtures.source(fileId: $0, container: container) },
            for: "movie-1"
        )
        engine.duration = 3000
    }

    private static func part(_ fileId: String, at seconds: Double = 0) -> PlaybackRequest {
        PlaybackRequest(
            fileId: fileId,
            mediaId: "movie-1",
            title: "Lawrence of Arabia",
            startPositionSeconds: seconds
        )
    }

    private var loadedFiles: [String] {
        engine.loaded.map { $0.url.pathComponents.dropLast().last ?? "" }
    }

    @Test(
        "both parts play in order as one film, on either engine",
        arguments: [("mp4", PlaybackEngineKind.avPlayer), ("mkv", .sampleBuffer)])
    func partsPlayInOrder(container: String, kind: PlaybackEngineKind) async {
        twoParts(container: container)
        let model = await playing(Self.part("part-1"))
        #expect(model.snapshot.duration == 6000)

        engine.simulate {
            $0.position = 3000
            $0.status = .ended
        }
        #expect(model.snapshot.status != .ended, "the end of a part is not the end of the film")
        await model.pendingWork?.value

        #expect(loadedFiles == ["part-1", "part-2"])
        #expect(app.kinds == [kind], "the engine, and its picture, is the same for both")
        #expect(model.snapshot.status == .playing)
        #expect(model.snapshot.position == 3000)
        #expect(model.partLabel == "Part 2 of 2")
        await eventually {
            playback.reports().contains { $0.fileId == "part-1" && $0.position == 3000 }
        }

        engine.simulate { $0.status = .ended }
        #expect(model.snapshot.status == .ended)
    }

    @Test("resuming in the second part starts there, and reports against it")
    func resumesInTheSecondPart() async {
        twoParts(container: "mp4", startPartIndex: 1)
        let model = await playing(Self.part("part-2", at: 500))

        #expect(loadedFiles == ["part-2"])
        #expect(engine.loaded.first?.startPositionSeconds == 500)
        #expect(model.snapshot.position == 3500)

        model.pause()
        await eventually {
            playback.reports().contains { $0.fileId == "part-2" && $0.position == 500 }
        }
    }

    @Test("seeking moves within the film, opening the other part only when it has to")
    func seeksAcrossParts() async {
        twoParts(container: "mkv")
        let model = await playing(Self.part("part-1"))

        model.seek(to: 1000)
        await model.pendingWork?.value
        #expect(engine.seeks == [1000])
        #expect(loadedFiles == ["part-1"])

        model.seek(to: 4000)
        await model.pendingWork?.value
        #expect(loadedFiles == ["part-1", "part-2"])
        #expect(engine.loaded.last?.startPositionSeconds == 1000)
        #expect(model.snapshot.position == 4000)
        #expect(model.snapshot.status == .playing)
        await eventually {
            playback.reports().contains { $0.fileId == "part-2" && $0.position == 1000 }
        }
    }

    @Test("a pause while the next part opens is kept")
    func pausingBetweenParts() async {
        twoParts(container: "mp4")
        let model = await playing(Self.part("part-1"))

        engine.simulate { $0.status = .ended }
        model.pause()
        await model.pendingWork?.value

        #expect(loadedFiles.last == "part-2")
        #expect(model.snapshot.status == .paused)
    }

    // MARK: - Tracks

    private static let english = PlaybackTrack(id: "1", label: "English", languageCode: "eng")
    private static let french = PlaybackTrack(id: "2", label: "Français", languageCode: "fra")

    @Test("the audio the viewer chose goes on in the next part")
    func audioChoiceIsCarried() async {
        twoParts(container: "mkv")
        engine.audioTracks = [Self.english, Self.french]
        let model = await playing(Self.part("part-1"))
        model.selectAudioTrack(id: "2")

        // The same language under another id.
        let french = PlaybackTrack(id: "7", label: "French", languageCode: "fra")
        engine.audioTracks = [Self.english, french]
        engine.simulate { $0.status = .ended }
        await model.pendingWork?.value

        #expect(model.snapshot.selectedAudioTrackID == "7")
    }

    @Test("a plan's subtitle files are offered beside the engine's and drawn over it")
    func sidecarSubtitlesAreShown() async throws {
        engine.subtitleTracks = [Self.english]
        playback.setPlan(
            Fixtures.plan(parts: [
                Fixtures.part(
                    fileId: "file-1",
                    sidecarSubtitles: [
                        Fixtures.sidecarSubtitle(title: "Signs", isForced: true),
                        Fixtures.sidecarSubtitle(sidecarId: "styled", webvttUrl: nil),
                    ]
                )
            ]),
            for: "file-1"
        )
        let model = await playing(cues: [SubtitleCue(start: 10, end: 12, text: "Harry Lime")])
        let tracks = model.snapshot.subtitleTracks
        #expect(tracks.map(\.isPlayable) == [true, true, false])
        let sidecar = try #require(tracks.dropFirst().first)
        #expect(sidecar.label == "Signs - Forced")

        model.selectSubtitleTrack(id: sidecar.id)
        await model.pendingWork?.value
        engine.simulate { $0.position = 11 }
        #expect(model.snapshot.selectedSubtitleTrackID == sidecar.id)
        #expect(model.snapshot.activeSubtitleText == "Harry Lime")

        model.selectSubtitleTrack(id: nil)
        #expect(model.snapshot.selectedSubtitleTrackID == nil)
        #expect(model.snapshot.activeSubtitleText == nil)
    }

    @Test("subtitles that could not be fetched are said to be, not shown as on")
    func unloadedSubtitlesAreReported() async throws {
        playback.setPlan(
            Fixtures.plan(parts: [
                Fixtures.part(fileId: "file-1", sidecarSubtitles: [Fixtures.sidecarSubtitle()])
            ]),
            for: "file-1"
        )
        let model = await playing(cues: nil)

        model.selectSubtitleTrack(id: try #require(model.snapshot.subtitleTracks.first).id)
        await model.pendingWork?.value

        #expect(model.snapshot.selectedSubtitleTrackID == nil)
        #expect(model.notice != nil)
    }

    // MARK: - Stalls

    /// A title with a smaller version to fall back on.
    private func offerSmallerVersion() {
        let sources = [
            Fixtures.source(fileId: "file-1", container: "mp4", width: 3840, height: 2160),
            Fixtures.source(fileId: "file-2", container: "mp4"),
        ]
        playback.setSources(sources, for: "movie-1")
        playback.setDowngrade(
            Fixtures.selection(source: sources[1], reason: .downgraded(height: 1080)),
            from: "file-1"
        )
    }

    /// Stall for `milliseconds`, mid-play.
    private func stall(for milliseconds: UInt64) {
        engine.simulate { $0.status = .buffering(.stall) }
        app.now += milliseconds
        engine.simulate { $0.status = .playing }
    }

    @Test("sustained stalling moves to the core's smaller file at the same place, and says so")
    func sustainedStallingDowngrades() async {
        offerSmallerVersion()
        let model = await playing()
        engine.simulate { $0.position = 1800 }

        stalls.isSustained = true
        engine.simulate { $0.status = .buffering(.stall) }
        await model.pendingWork?.value

        #expect(loadedFiles == ["file-1", "file-2"])
        #expect(engine.loaded.last?.startPositionSeconds == 1800)
        #expect(model.notice?.message.contains("1080p") == true)
        #expect(
            telemetry.events().contains(.sourceSwitch(from: "file-1", to: "file-2", trigger: .auto))
        )

        // Taken back, it stays taken back.
        model.undoSwitch()
        await model.pendingWork?.value
        #expect(loadedFiles.last == "file-1")
        #expect(model.notice == nil)
        engine.simulate { $0.status = .buffering(.stall) }
        await settle()
        #expect(playback.downgradesAsked() == ["file-1"])
        #expect(
            telemetry.events().contains(
                .sourceSwitch(from: "file-2", to: "file-1", trigger: .manual))
        )
    }

    @Test("one long stall counts before it ends")
    func longStallDowngrades() async {
        offerSmallerVersion()
        let model = await playing()
        engine.simulate { $0.status = .buffering(.stall) }
        #expect(playback.downgradesAsked().isEmpty)

        stalls.isSustained = true
        model.checkStall()
        await model.pendingWork?.value

        #expect(loadedFiles.last == "file-2")
    }

    @Test("a version the viewer chose is never switched away from")
    func chosenVersionIsKept() async {
        offerSmallerVersion()
        _ = await playing(isSourcePinned: true)

        stalls.isSustained = true
        engine.simulate { $0.status = .buffering(.stall) }
        await settle()

        #expect(playback.downgradesAsked().isEmpty)
        #expect(loadedFiles == ["file-1"])
    }

    @Test("waiting for a start, a seek or a resume is not a stall")
    func purposefulWaitsAreNotStalls() async {
        _ = await playing()
        stalls.isSustained = true

        for reason in [BufferingReason.startup, .seek, .resume] {
            engine.simulate { $0.status = .buffering(reason) }
            app.now += 5000
            engine.simulate { $0.status = .playing }
        }

        #expect(stalls.started == 0)
        #expect(telemetry.events() == [.start(fileId: "file-1", audioTrackIndex: nil)])
    }

    @Test("each part's stalls are judged on their own")
    func anotherPartStartsAfresh() async {
        twoParts(container: "mp4")
        let model = await playing(Self.part("part-1"))
        let before = stalls.resets

        engine.simulate { $0.status = .ended }
        await model.pendingWork?.value

        #expect(loadedFiles.last == "part-2")
        #expect(stalls.resets == before + 1)
    }

    // MARK: - Telemetry

    @Test("the first frame is a start, with the audio track playing, and a later stall is not one")
    func startsAndStallsAreRecorded() async {
        playback.setSources(
            [Fixtures.source(container: "mkv", audioLanguages: ["eng", "fra"])],
            for: "movie-1"
        )
        engine.audioTracks = [
            Self.english,
            PlaybackTrack(id: "2", label: "Français", languageCode: "fra", isDefault: true),
        ]
        let model = makeModel()
        await model.start()
        stall(for: 800)
        #expect(telemetry.events().isEmpty, "nothing has been shown yet")

        engine.simulate { $0.hasRenderedFirstFrame = true }
        stall(for: 1500)

        #expect(
            telemetry.events() == [
                .start(fileId: "file-1", audioTrackIndex: 1),
                .rebuffer(fileId: "file-1", durationMs: 1500),
            ]
        )
    }

    @Test("a file with one audio track needs no menu to say which is playing")
    func onlyAudioTrackIsTheFirst() async {
        playback.setSources([Fixtures.source(container: "mp4")], for: "movie-1")

        _ = await playing()

        #expect(telemetry.events() == [.start(fileId: "file-1", audioTrackIndex: 0)])
    }

    @Test(
        "a failure before the first frame is a failure to start, and why is said",
        arguments: [(true, StartFailureCause.network), (false, .other)])
    func startFailuresAreRecorded(isConnectionLoss: Bool, cause: StartFailureCause) async {
        engine.loadFailure = PlaybackFailure(message: "no", isConnectionLoss: isConnectionLoss)

        await makeModel().start()

        #expect(
            telemetry.events()
                == [.startFailure(fileId: "file-1", cause: cause, audioTrackIndex: nil)]
        )
    }

    @Test("a failure mid-film is not a failure to start")
    func laterFailuresAreNotRecorded() async {
        _ = await playing()

        engine.simulate { $0.status = .failed(PlaybackFailure(message: "gone")) }

        #expect(telemetry.events() == [.start(fileId: "file-1", audioTrackIndex: nil)])
    }

    @Test("a later part is not a second start, and its stalls are its own")
    func partsAreOneStart() async {
        twoParts(container: "mp4")
        let model = await playing(Self.part("part-1"))
        engine.simulate { $0.status = .ended }
        await model.pendingWork?.value
        engine.simulate { $0.hasRenderedFirstFrame = true }
        stall(for: 700)

        #expect(
            telemetry.events() == [
                .start(fileId: "part-1", audioTrackIndex: 0),
                .rebuffer(fileId: "part-2", durationMs: 700),
            ]
        )
    }

    @Test("a request's worth of events is sent without waiting for a pause")
    func fullBatchIsSent() async {
        let telemetry = FakeTelemetryRepository(waiting: telemetryMaxEventsPerRequest() - 1)
        let recorder = TelemetryRecorder(telemetry: telemetry)
        recorder.begin(fileId: "file-1")

        recorder.firstFrame(audioTrackIndex: nil)
        await recorder.pendingFlush?.value
        recorder.stalled(milliseconds: 10)

        #expect(telemetry.flushCount() == 1)
    }

    @Test("switching version by hand holds the place and is recorded as the viewer's")
    func manualSwitchHoldsThePlace() async {
        offerSmallerVersion()
        let model = await playing()
        engine.simulate { $0.position = 900 }
        model.pause()

        model.switchVersion(to: "file-2")
        await model.pendingWork?.value

        #expect(engine.loaded.last?.startPositionSeconds == 900)
        #expect(model.snapshot.status == .paused, "switching started a paused film")
        #expect(model.currentSource?.fileId == "file-2")
        #expect(
            telemetry.events().contains(
                .sourceSwitch(from: "file-1", to: "file-2", trigger: .manual))
        )
    }

    @Test("what the engine says of the last file while the next is planned is not of the next")
    func lateReportsOfTheLastFileAreIgnored() async {
        offerSmallerVersion()
        let model = await playing()
        var status: PlaybackStatus?
        var resumed: Bool?
        playback.setWhilePlanning { [engine] in
            engine.simulate { $0.bufferedAhead = 30 }
            status = model.snapshot.status
            model.play()
            resumed = engine.snapshot.status == .playing
        }
        engine.loadFailure = PlaybackFailure(message: "no")

        model.switchVersion(to: "file-2")
        await model.pendingWork?.value

        #expect(status == .loading)
        #expect(resumed == false, "the last file started again")
        let starts = telemetry.events().filter {
            switch $0 {
            case .start(let fileId, _), .startFailure(let fileId, _, _): fileId == "file-2"
            default: false
            }
        }
        #expect(starts.count == 1)
        guard case .startFailure = starts.first else {
            Issue.record("a file that never opened was recorded as started")
            return
        }
    }

    @Test("a version that cannot be planned says so, and leaves the last one to go back to")
    func failedSwitchCanBeLeft() async {
        twoParts(container: "mp4")
        let model = await playing(Self.part("part-1"))
        let failure = BeamFailure(message: "The server had a problem")
        playback.fail(with: failure)

        // Twice, as someone does with a version that will not open.
        for _ in 1...2 {
            model.switchVersion(to: "file-2")
            await model.pendingWork?.value
            engine.simulate { $0.bufferedAhead = 30 }
            #expect(model.snapshot.status == .failed(PlaybackFailure.from(failure)))
        }
        playback.fail(with: nil)

        model.play()
        #expect(model.snapshot.status == .playing)

        engine.simulate { $0.position = 640 }
        model.pause()
        await eventually {
            playback.reports().contains {
                $0.fileId == "part-1" && $0.position == 640 && $0.forced
            }
        }

        model.play()
        engine.simulate {
            $0.position = 3000
            $0.status = .ended
        }
        await model.pendingWork?.value
        #expect(loadedFiles == ["part-1", "part-2"])
        #expect(model.snapshot.status == .playing)
    }

    @Test("after a version that cannot be planned, the last file's stalls are its own again")
    func failedSwitchKeepsTelemetry() async {
        twoParts(container: "mp4")
        let model = await playing(Self.part("part-1"))
        playback.fail(with: BeamFailure(message: "The server had a problem"))
        for _ in 1...2 {
            model.switchVersion(to: "file-2")
            await model.pendingWork?.value
        }
        playback.fail(with: nil)

        model.play()
        stall(for: 700)
        #expect(
            startsAndStalls() == [
                .start(fileId: "part-1", audioTrackIndex: 0),
                .rebuffer(fileId: "part-1", durationMs: 700),
            ]
        )

        // Left again, this time by seeking into the other part.
        playback.fail(with: BeamFailure(message: "The server had a problem"))
        model.switchVersion(to: "file-2")
        await model.pendingWork?.value
        model.seek(to: 4000)
        await model.pendingWork?.value
        engine.simulate { $0.hasRenderedFirstFrame = true }
        stall(for: 300)

        #expect(loadedFiles == ["part-1", "part-2"])
        #expect(
            startsAndStalls() == [
                .start(fileId: "part-1", audioTrackIndex: 0),
                .rebuffer(fileId: "part-1", durationMs: 700),
                .rebuffer(fileId: "part-2", durationMs: 300),
            ]
        )
    }

    /// What was reported of files that played.
    private func startsAndStalls() -> [FakeTelemetryRepository.Event] {
        telemetry.events().filter {
            switch $0 {
            case .start, .rebuffer: true
            case .startFailure, .sourceSwitch: false
            }
        }
    }

    @Test(
        "a version left while it was opening is there to go back to, before it opens or after",
        arguments: [false, true])
    func versionLeftWhileOpeningCanBeReturnedTo(playsBeforeItOpens: Bool) async {
        twoParts(container: "mp4")
        let model = await playing()
        let failure = BeamFailure(message: "The server had a problem")
        engine.whileLoading = { [playback, engine] in
            playback.fail(with: failure)
            model.switchVersion(to: "file-2")
            await model.pendingWork?.value
            playback.fail(with: nil)
            #expect(model.snapshot.status == .failed(PlaybackFailure.from(failure)))
            if playsBeforeItOpens {
                model.play()
                #expect(model.snapshot.status == .loading)
                #expect(engine.snapshot.status != .playing, "the file before started again")
            }
        }

        model.switchVersion(to: "part-1")
        await model.pendingWork?.value
        if !playsBeforeItOpens {
            #expect(engine.snapshot.status == .paused, "a version that was left started playing")
            model.play()
        }
        #expect(model.snapshot.status == .playing)
        engine.simulate { $0.hasRenderedFirstFrame = true }
        #expect(startsAndStalls().last == .start(fileId: "part-1", audioTrackIndex: 0))

        engine.simulate { $0.position = 640 }
        model.pause()
        await eventually {
            playback.reports().contains {
                $0.fileId == "part-1" && $0.position == 640 && $0.forced
            }
        }

        model.play()
        engine.simulate {
            $0.position = 3000
            $0.status = .ended
        }
        await model.pendingWork?.value
        #expect(loadedFiles == ["file-1", "part-1", "part-2"])
        #expect(model.snapshot.status == .playing)
    }

    @Test("a version that was planned but did not open has no place to report")
    func unopenedVersionIsNotReported() async {
        offerSmallerVersion()
        let model = await playing()
        engine.loadFailure = PlaybackFailure(message: "no")
        model.switchVersion(to: "file-2")
        await model.pendingWork?.value

        // The engine may still answer, with the file before.
        model.play()
        engine.simulate { $0.position = 640 }
        model.pause()
        await settle()

        #expect(!playback.reports().contains { $0.fileId == "file-2" || $0.position == 640 })
    }
}

/// A monitor whose verdict the test decides.
private final class ScriptedStalls: RebufferMonitorProtocol, @unchecked Sendable {
    var isSustained = false
    private(set) var started = 0
    private(set) var resets = 0

    func stallStarted(nowMs: UInt64) -> Bool {
        started += 1
        return isSustained
    }
    func stallEnded(nowMs: UInt64) -> Bool { isSustained }
    func poll(nowMs: UInt64) -> Bool { isSustained }
    func reset() { resets += 1 }
    func excuseStall() {}
}
