import BeamDesignSystem
import BeamFFI
import BeamUI
import SwiftUI

/// The operator's anonymous playback counts, as sections of the admin form.
struct PlaybackTelemetrySections: View {
    let model: PlaybackTelemetryModel

    var body: some View {
        Section("Playback") {
            Picker("Period", selection: period) {
                ForEach(PlaybackTelemetryModel.ranges, id: \.self) { days in
                    Text("Last \(days) days").tag(days)
                }
            }
            switch model.summary {
            case .idle, .loading:
                ProgressView()
            case .failed(let message):
                Label(message, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(BeamTheme.Colors.caution)
                Button("Try again") { Task { await model.load() } }
            case .loaded(let summary):
                totals(summary)
            }
        }
        if let summary = model.summary.value {
            failures("Failure rate by video codec", summary.byVideoCodec) { $0.uppercased() }
            failures("Failure rate by audio codec", summary.byAudioCodec) { $0.uppercased() }
            failures("Failure rate by client", summary.byClient, PlaybackTelemetryLabel.client)
            stalls(summary.rebufferHistogram)
            switches(summary.switches)
        }
    }

    private var period: Binding<Int> {
        Binding(
            get: { model.days },
            set: { days in Task { await model.show(days: days) } }
        )
    }

    @ViewBuilder
    private func totals(_ summary: PlaybackTelemetrySummary) -> some View {
        if !summary.enabled {
            VStack(alignment: .leading, spacing: BeamTheme.Spacing.tight) {
                Text("Collection is off").font(.headline)
                caption(
                    """
                    Clients report nothing until BEAM_PLAYBACK_TELEMETRY_ENABLED \
                    is set. Counts kept while it was on are still shown.
                    """
                )
            }
        }
        LabeledContent("Started", value: "\(summary.started)")
        LabeledContent("Failed", value: PlaybackTelemetryLabel.failures(summary))
        LabeledContent("Stalls", value: "\(summary.rebuffers)")
        LabeledContent("Switches", value: "\(summary.sourceSwitches)")
        caption("\(summary.from) to \(summary.to), UTC. Kept \(summary.retentionDays) days.")
    }

    private func failures(
        _ title: String,
        _ rows: [FailureRateRow],
        _ label: @escaping (String) -> String
    ) -> some View {
        Section(title) {
            if rows.isEmpty { caption("No playback reported") }
            ForEach(rows, id: \.label) { row in
                VStack(alignment: .leading, spacing: BeamTheme.Spacing.tight) {
                    LabeledContent(
                        label(row.label),
                        value: PlaybackTelemetryLabel.percent(row.failureRate)
                    )
                    caption("\(row.failed) of \(row.started + row.failed) failed to start")
                }
            }
        }
    }

    private func stalls(_ rows: [RebufferBucketRow]) -> some View {
        Section("Stalls by length") {
            ForEach(rows, id: \.bucket) { row in
                LabeledContent(PlaybackTelemetryLabel.bucket(row.bucket), value: "\(row.count)")
            }
        }
    }

    private func switches(_ rows: [SourceSwitchRow]) -> some View {
        Section("Source switches") {
            if rows.isEmpty { caption("No source switches") }
            ForEach(rows, id: \.self) { row in
                VStack(alignment: .leading, spacing: BeamTheme.Spacing.tight) {
                    LabeledContent(
                        """
                        \(PlaybackTelemetryLabel.height(row.fromHeightClass)) to \
                        \(PlaybackTelemetryLabel.height(row.toHeightClass))
                        """,
                        value: "\(row.count)"
                    )
                    caption(
                        """
                        \(PlaybackTelemetryLabel.client(row.clientKind)), \
                        \(PlaybackTelemetryLabel.trigger(row.trigger))
                        """
                    )
                }
            }
        }
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
    }
}
