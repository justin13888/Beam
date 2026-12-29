import BeamCore
import BeamFFI
import BeamModel
import BeamPlayback
import BeamTesting
import Foundation
import Testing

@testable import BeamPlayer

/// What becomes of playback as its connection drops, slows and comes back, and
/// how the next episode is got ready meanwhile.
///
/// The rules are the core's and are the real ones here: this is what the player
/// makes of them.
@MainActor
@Suite("Player recovery")
struct PlayerRecoveryTests {
    private let engine = FakePlaybackEngine()
    private let playback = FakePlaybackRepository()
    private let catalog = FakeCatalogRepository()
    private let telemetry = FakeTelemetryRepository()
    private let network = FakeNetwork()
    private let nextFile = FakeNextFile()
    private let waits = ManualWaits()
    private let time = Time()

    @MainActor
    private final class Time {
        var now: UInt64 = 0
    }

    private static let episode = PlaybackRequest(
        fileId: "file-1",
        mediaId: "show-1",
        episodeId: "episode-1",
        title: "Pole to Pole"
    )

    /// An episode of 3000 seconds at 900, with a smaller version of it, and
    /// another episode after it.
    private func playing(isSourcePinned: Bool = false, autoplay: Bool = true) async -> PlayerModel {
        engine.duration = 3000
        let sources = [
            Fixtures.source(fileId: "file-1", container: "mp4", sizeBytes: 3_000_000_000),
            Fixtures.source(fileId: "file-1-small", container: "mp4"),
        ]
        playback.setSources(sources, for: "episode-1")
        playback.setDowngrade(Fixtures.selection(source: sources[1]), from: "file-1")
        playback.setGrantsMedia(true)
        catalog.setUpNext(Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"))
        playback.setSelection(
            Fixtures.selection(source: Fixtures.source(fileId: "file-2-hd", container: "mp4"))
        )
        let model = PlayerModel(
            request: Self.episode,
            services: PlayerServices(
                playback: playback,
                catalog: catalog,
                telemetry: telemetry,
                network: network,
                makeEngine: { [engine] _ in engine },
                nextFile: nextFile,
                memoryBytes: { 1 << 30 },
                now: { [time] in time.now },
                sleep: { [waits] in try await waits.wait($0) }
            ),
            isSourcePinned: isSourcePinned,
            autoplayNextEpisode: autoplay
        )
        await model.start()
        engine.simulate {
            $0.hasRenderedFirstFrame = true
            $0.position = 900
            $0.bufferedAhead = 30
        }
        // Whatever a change of network sets off has been, once it is known.
        await eventually { !playback.speedsAsked().isEmpty }
        return model
    }

    private func isFailed(_ model: PlayerModel) -> Bool {
        if case .failed = model.snapshot.status { return true }
        return false
    }

    private func fail(_ failure: ReadFailure, buffered: Double) {
        engine.simulate {
            $0.reading = .failed(failure)
            $0.bufferedAhead = buffered
        }
    }

    // MARK: - Reads that fail

    @Test("a read that fails is made again quietly while there is film left, then visibly")
    func retriesQuietlyThenVisibly() async {
        let model = await playing()

        fail(.noAnswer, buffered: 20)
        #expect(model.waitMessage == nil)
        await eventually { waits.asked().count == 1 }
        #expect(engine.retries == 0)
        waits.finish()
        await eventually { engine.retries == 1 }

        fail(.noAnswer, buffered: 0)
        #expect(model.waitMessage == "Reconnecting...")
        await eventually { waits.asked().count == 2 }
        #expect(waits.asked()[1] > waits.asked()[0])

        engine.simulate { $0.reading = .going }
        #expect(model.waitMessage == nil)
        #expect(model.snapshot.position == 900)
        #expect(engine.loaded.count == 1)
    }

    @Test("a network that comes back is used at once, from the same place")
    func networkReturns() async {
        let model = await playing()
        network.change { $0.isAvailable = false }
        fail(.noAnswer, buffered: 0)

        network.change { $0.isAvailable = true }
        await eventually { engine.retries == 1 }
        #expect(model.snapshot.position == 900)

        engine.simulate { $0.reading = .going }
        network.change { $0.isAvailable = false }
        network.change { $0.isAvailable = true }
        await settle()
        #expect(engine.retries == 1, "nothing was waiting for it")
    }

    @Test(
        "a server that says no is not asked again, and what it said is told apart",
        arguments: [ReadFailure.refused, .missing])
    func refusalStops(failure: ReadFailure) async {
        let model = await playing()

        fail(failure, buffered: 20)

        let cause: StopCause = failure == .refused ? .refused : .missing
        #expect(model.snapshot.status == .failed(PlaybackFailure(stoppedBy: cause)))
        #expect(model.waitMessage == nil)
        await settle()
        #expect(waits.asked().isEmpty)
        #expect(engine.retries == 0)
    }

    @Test(
        "a server that stays away is given up on, and why is said",
        arguments: [(ReadFailure.noAnswer, StopCause.unreachable), (.serverError, .serverError)])
    func givesUp(failure: ReadFailure, cause: StopCause) async {
        let model = await playing()
        fail(failure, buffered: 0)
        time.now += 60_000
        engine.simulate { $0.reading = .retrying }

        fail(failure, buffered: 0)

        #expect(model.snapshot.status == .failed(PlaybackFailure(stoppedBy: cause)))
        #expect(model.snapshot.position == 900)
    }

    @Test("every reason to stop has words of its own")
    func stopsAreToldApart() {
        let causes: [StopCause] = [.unreachable, .serverError, .refused, .missing]
        #expect(Set(causes.map { PlaybackFailure(stoppedBy: $0).message }).count == causes.count)
    }

    // MARK: - Stalls

    /// Stall for longer than any link is given.
    private func stallForLong(buffered: Double = 0) {
        engine.simulate {
            $0.status = .buffering(.stall)
            $0.bufferedAhead = buffered
        }
        time.now += 20_000
        engine.simulate {
            $0.status = .playing
            $0.bufferedAhead = 30
        }
    }

    @Test("a link that is too slow is left for a smaller file")
    func slowLinkDowngrades() async {
        let model = await playing()

        stallForLong()
        await model.pendingWork?.value

        #expect(playback.downgradesAsked() == ["file-1"])
        #expect(model.currentSource?.fileId == "file-1-small")
    }

    @Test(
        "a stall that was not the link's fault leaves the file alone",
        arguments: ["server gone", "device offline", "read failed", "slow device"])
    func otherStallsAreExcused(reason: String) async {
        let model = await playing()
        switch reason {
        case "server gone": playback.setReachable(false)
        case "device offline": network.change { $0.isAvailable = false }
        case "read failed": fail(.noAnswer, buffered: 0)
        default: break
        }
        await settle()

        stallForLong(buffered: reason == "slow device" ? 30 : 0)
        await model.pendingWork?.value
        await settle()
        // Nor is it held against the next one.
        playback.setReachable(true)
        network.change { $0.isAvailable = true }
        engine.simulate { $0.reading = .going }
        await settle()
        engine.simulate {
            $0.status = .buffering(.stall)
            $0.bufferedAhead = 0
        }
        engine.simulate { $0.status = .playing }
        await model.pendingWork?.value
        await settle()

        #expect(playback.downgradesAsked().isEmpty)
        #expect(engine.loaded.count == 1)
    }

    @Test("a version the viewer chose is kept, however slow the link")
    func pinnedVersionIsKept() async {
        let model = await playing(isSourcePinned: true)

        stallForLong()
        await model.pendingWork?.value
        await settle()

        #expect(playback.downgradesAsked().isEmpty)
        #expect(engine.loaded.count == 1)
    }

    @Test("a stall that drags on has the server asked, and is said to wait on one that is gone")
    func unreachableServerIsSaid() async {
        let model = await playing()
        playback.setReachable(false)
        engine.simulate {
            $0.status = .buffering(.stall)
            $0.bufferedAhead = 0
        }
        time.now += 4_999
        model.checkStall()
        await settle()
        #expect(playback.reachabilityAsked() == 0)

        time.now += 1
        model.checkStall()
        await eventually { model.waitMessage?.contains("cannot be reached") == true }

        playback.setReachable(true)
        model.checkStall()
        await eventually { model.waitMessage == "Reconnecting..." }
        #expect(engine.retries == 1, "the server is back, so the film is read again")
        engine.simulate { $0.reading = .going }
        #expect(model.waitMessage == nil)
    }

    // MARK: - Buffers

    @Test("the engine reads as far ahead as the core says, and less once the link is metered")
    func bufferGoalFollowsTheNetwork() async {
        let model = await playing()
        // 3 GB over the 6240 seconds the catalogue gives.
        let rate: UInt64 = 3_000_000_000 * 8 / 6240
        func goal(isMetered: Bool) -> BufferGoal {
            bufferGoal(averageBps: rate, memoryBytes: 1 << 30, isMetered: isMetered)
        }
        #expect(engine.bufferGoal == goal(isMetered: false))

        network.change { $0.isMetered = true }

        await eventually { engine.bufferGoal == goal(isMetered: true) }
        #expect(model.waitMessage == nil)
    }

    // MARK: - The next episode

    /// Move to `position`, with the film here up to `end`.
    private func reach(_ position: Double, bufferedTo end: Double) {
        engine.simulate {
            $0.position = position
            $0.bufferedAhead = end - position
        }
    }

    @Test("near the end the next version is chosen, and once this one is here it is opened")
    func nextEpisodeIsGotReady() async throws {
        // Measured a whole episode ago.
        playback.setLinkSpeed(measurable: nil, old: 24_000_000)
        let model = await playing()
        reach(2_700, bufferedTo: 3_000)
        await settle()
        #expect(playback.selectionsAsked().isEmpty)

        reach(2_900, bufferedTo: 2_950)
        await eventually { model.nextEpisode?.fileId == "file-2-hd" }
        #expect(playback.selectionsAsked().map(\.mediaId) == ["episode-2"])
        #expect(playback.selectionsAsked().map(\.linkBps) == [24_000_000])
        await settle()
        #expect(nextFile.held == nil)

        reach(2_910, bufferedTo: 3_000)
        await eventually { nextFile.held != nil }
        reach(2_920, bufferedTo: 3_000)
        await settle()
        #expect(nextFile.preparations == 1)
        let held = try #require(nextFile.held)
        #expect(held.fileId == "file-2-hd")
        #expect(held.item.url.absoluteString == held.grant?.streamUrl)
        #expect(playback.speedsAsked().allSatisfy { !$0.mayMeasure })

        // It was not played, and nothing says it was.
        #expect(!playback.reports().contains { $0.fileId.hasPrefix("file-2") })
        #expect(telemetry.events() == [.start(fileId: "file-1", audioTrackIndex: 0)])
        #expect(engine.loaded.count == 1)

        // Its player opens what was read, and asks for no other grant.
        await model.stop()
        let next = try #require(model.nextEpisode?.fileId)
        let granted = playback.granted().count
        let player = PlayerModel(
            request: PlaybackRequest(
                fileId: next,
                mediaId: "show-1",
                episodeId: "episode-2",
                title: "Pole to Pole"
            ),
            services: PlayerServices(
                playback: playback,
                catalog: catalog,
                telemetry: telemetry,
                network: network,
                makeEngine: { [engine] _ in engine },
                nextFile: nextFile
            )
        )
        await player.start()
        #expect(engine.loaded.last?.url == held.item.url)
        #expect(playback.granted().count == granted)
    }

    @Test(
        "what was got ready is dropped once it is not wanted",
        arguments: ["dismissed", "sought back", "metered", "stalled", "read failed"])
    func preparationIsDropped(reason: String) async {
        let model = await playing()
        reach(2_900, bufferedTo: 3_000)
        await eventually { nextFile.held != nil }

        switch reason {
        case "dismissed": model.dismissUpNext()
        case "sought back":
            model.seek(to: 100)
            await model.pendingWork?.value
        case "metered": network.change { $0.isMetered = true }
        case "stalled": engine.simulate { $0.status = .buffering(.stall) }
        default: fail(.noAnswer, buffered: 100)
        }

        await eventually { nextFile.held == nil }
        #expect(model.nextEpisode?.fileId == "file-2", "back to the file the catalogue names")
    }

    @Test("a preparation under way when it is dropped comes to nothing")
    func droppedPreparationIsAbandoned() async {
        let model = await playing()
        playback.setWhilePlanning { model.dismissUpNext() }

        reach(2_900, bufferedTo: 3_000)
        await eventually { playback.plannedFiles().contains { $0.fileId == "file-2-hd" } }
        await settle()

        #expect(nextFile.preparations == 0)
        #expect(!model.shouldOfferUpNext)
    }

    @Test("with autoplay off nothing is got ready")
    func noAutoplayNoPreparation() async {
        let model = await playing(autoplay: false)

        reach(2_900, bufferedTo: 3_000)
        await settle()

        #expect(model.nextEpisode == nil)
        #expect(playback.selectionsAsked().isEmpty)
        #expect(nextFile.preparations == 0)
    }

    // MARK: - The report

    @Test("a report says how it went, and not what was watched, where or by whom")
    func reportIsPrivate() async {
        playback.setLinkSpeed(measurable: nil, remembered: 24_000_000)
        let model = await playing()
        await settle()
        time.now += 10_000
        fail(.noAnswer, buffered: 0)
        engine.simulate { $0.reading = .retrying }
        fail(.refused, buffered: 0)
        #expect(isFailed(model))

        let report = model.playbackReport()

        for expected in [
            "24.0 Mbit/s", "Position: 900.0 s", "tried again: 1", "refused by the server",
        ] {
            #expect(report.contains(expected))
        }
        for secret in [
            "Pole to Pole", "file-1", "episode-1", "show-1", "beam.invalid", "http",
            "beam_session", "opaque", "grant",
        ] {
            #expect(!report.contains(secret))
        }
    }
}
