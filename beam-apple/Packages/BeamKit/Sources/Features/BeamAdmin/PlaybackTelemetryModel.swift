import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// What clients reported about playback, over a range of days the operator
/// picks.
@MainActor
@Observable
public final class PlaybackTelemetryModel {
    /// The ranges offered, in days ending today. The server keeps a year.
    public static let ranges = [7, 30, 90, 365]

    /// The counts for the range picked.
    public private(set) var summary: LoadState<PlaybackTelemetrySummary> = .idle
    /// How many days it covers.
    public private(set) var days = 30

    @ObservationIgnored private let admin: any AdminRepository
    @ObservationIgnored private let now: @MainActor () -> Date

    /// Build a model over the admin seam.
    ///
    /// - Parameter now: the moment the ranges end at.
    public init(
        admin: any AdminRepository,
        now: @escaping @MainActor () -> Date = { Date() }
    ) {
        self.admin = admin
        self.now = now
    }

    /// Show another range.
    public func show(days: Int) async {
        self.days = days
        await load()
    }

    /// Load the range picked.
    ///
    /// The last answer stays on screen until the next arrives, so changing the
    /// range does not empty the page.
    public func load() async {
        let asked = days
        if summary.value == nil { summary = .loading }
        // The server counts by the UTC day, whatever the operator's own is.
        let today = now()
        let first = today.addingTimeInterval(-Double(asked - 1) * 86_400)
        let answer: LoadState<PlaybackTelemetrySummary>
        do {
            answer = .loaded(
                try await admin.playbackTelemetry(from: Self.day(first), to: Self.day(today))
            )
        } catch {
            answer = .failed(BeamFailure.from(error).message)
        }
        // Another range was picked while this one was on its way.
        guard asked == days else { return }
        summary = answer
    }

    private static func day(_ date: Date) -> String {
        date.formatted(.iso8601.year().month().day())
    }
}

/// The server's names for things, in words a person reads.
enum PlaybackTelemetryLabel {
    static func client(_ kind: String) -> String {
        switch kind {
        case "android": "Android"
        case "android_tv": "Android TV"
        case "apple_ios": "iPhone and iPad"
        case "apple_tvos": "Apple TV"
        case "apple_macos": "Mac"
        case "web_chromium": "Chrome and Edge"
        case "web_firefox": "Firefox"
        case "web_safari": "Safari"
        case "web_other": "Another browser"
        default: "Other"
        }
    }

    static func height(_ heightClass: String) -> String {
        switch heightClass {
        case "sd": "SD"
        case "hd": "720p"
        case "fhd": "1080p"
        case "uhd": "4K"
        default: "Unknown"
        }
    }

    static func bucket(_ bucket: RebufferBucket) -> String {
        switch bucket {
        case .under1Secs: "Under 1 second"
        case .from1To3Secs: "1 to 3 seconds"
        case .from3To10Secs: "3 to 10 seconds"
        case .from10To30Secs: "10 to 30 seconds"
        case .atLeast30Secs: "30 seconds or more"
        }
    }

    static func trigger(_ trigger: SwitchTrigger) -> String {
        switch trigger {
        case .manual: "chosen by the viewer"
        case .auto: "after sustained stalling"
        }
    }

    /// How many starts failed, and what share of them that is: "4 (4%)".
    static func failures(_ summary: PlaybackTelemetrySummary) -> String {
        let attempts = summary.started + summary.failed
        guard attempts > 0 else { return "0" }
        return "\(summary.failed) (\(percent(Double(summary.failed) / Double(attempts))))"
    }

    /// A rate from 0 to 1 as a whole percentage.
    static func percent(_ rate: Double) -> String { "\(Int((rate * 100).rounded()))%" }
}
