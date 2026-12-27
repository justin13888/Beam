import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamAdmin

/// The playback counts on the admin screen.
@MainActor
@Suite("Playback telemetry model")
struct PlaybackTelemetryModelTests {
    private let admin = FakeAdminRepository()

    /// 2026-12-27, half an hour before midnight UTC.
    private static let lateEvening = Date(timeIntervalSince1970: 1_798_414_200)

    private func makeModel() -> PlaybackTelemetryModel {
        PlaybackTelemetryModel(admin: admin, now: { Self.lateEvening })
    }

    @Test("a range is whole UTC days that end today, and count it")
    func rangesEndToday() async {
        admin.setTelemetry(Fixtures.playbackTelemetry())
        let model = makeModel()

        await model.load()
        await model.show(days: 7)

        #expect(admin.telemetryRanges() == ["2026-11-28/2026-12-27", "2026-12-21/2026-12-27"])
        #expect(model.summary.value?.started == 96)
    }

    @Test("counts kept from before collection was turned off are still shown")
    func countsOutliveCollection() async {
        admin.setTelemetry(Fixtures.playbackTelemetry(enabled: false))
        let model = makeModel()

        await model.load()

        #expect(model.summary.value?.enabled == false)
        #expect(model.summary.value?.rebuffers == 7)
    }

    @Test("a failure is said, and loading again recovers from it")
    func failureCanBeRetried() async {
        let model = makeModel()
        admin.fail(with: BeamFailure(message: "The server is busy"))
        await model.load()
        #expect(model.summary.failure == "The server is busy")

        admin.fail(with: nil)
        admin.setTelemetry(Fixtures.playbackTelemetry())
        await model.load()
        #expect(model.summary.value != nil)
    }

    @Test("the failure rate is of every attempt, and of none is nothing")
    func failureRateCountsAttempts() {
        var summary = Fixtures.playbackTelemetry()
        #expect(PlaybackTelemetryLabel.failures(summary) == "4 (4%)")

        summary.started = 0
        summary.failed = 0
        #expect(PlaybackTelemetryLabel.failures(summary) == "0")
    }

    @Test("the admin screen loads them with everything else, and not for a non-administrator")
    func adminScreenLoadsTelemetry() async {
        admin.setTelemetry(Fixtures.playbackTelemetry())
        let screen = AdminModel(admin: admin, catalog: FakeCatalogRepository())
        await screen.load()
        #expect(screen.telemetry.summary.value != nil)

        let refused = FakeAdminRepository()
        refused.fail(with: BeamFailure(message: "admin access required", isForbidden: true))
        let screenOfAnother = AdminModel(admin: refused, catalog: FakeCatalogRepository())
        await screenOfAnother.load()
        #expect(screenOfAnother.isForbidden)
        #expect(refused.telemetryRanges().isEmpty)
    }
}
