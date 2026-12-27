import BeamFFI
import BeamPlayback
import BeamTesting
import Testing

/// How often a position is offered to the core, and which file it is for.
@MainActor
@Suite("Progress reporter")
struct ProgressReporterTests {
    private let playback = FakePlaybackRepository()
    private let waits = ManualWaits()

    private func makeReporter() -> BeamPlayback.ProgressReporter {
        BeamPlayback.ProgressReporter(
            playback: playback,
            sleep: { [waits] in try await waits.wait($0) }
        )
    }

    @Test("a position is sampled at the core's interval, and left to its throttle")
    func samplesAtTheCoresInterval() async {
        let reporter = makeReporter()
        reporter.start { .init(fileId: "file-1", position: 30, duration: 100) }
        let interval = Duration.seconds(progressReportIntervalSecs())

        await eventually { waits.asked() == [interval] }
        #expect(playback.reports().isEmpty)
        waits.finish()

        await eventually { waits.asked() == [interval, interval] }
        #expect(playback.reports().map(\.position) == [30])
        #expect(playback.reports().map(\.forced) == [false])
        reporter.stop()
    }

    @Test("a position that is not a moment is not reported")
    func nonsenseIsNotReported() async {
        let reporter = makeReporter()

        await reporter.flush(.init(fileId: "file-1", position: .nan, duration: nil))
        await reporter.flush(.init(fileId: "file-1", position: -1, duration: nil))

        #expect(playback.reports().isEmpty)
    }
}
