import BeamDesignSystem
import BeamFFI
import BeamPlayback
import BeamUI
import Foundation
import SwiftUI

#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// Everything the stats are made from.
struct PlaybackReading {
    var engine: PlaybackEngineKind
    /// The file's own state, not the whole film's.
    var snapshot: PlaybackSnapshot
    var measured: PlaybackStats
    /// The version playing, where the catalogue knows it.
    var source: MediaSourceView?
    /// The file playing: the source's own, or one of its parts.
    var fileId: String?
    /// Whether the part playing is the one `source` describes.
    var isFirstPart: Bool
    /// The audio track playing, as the catalogue describes it.
    var audio: AudioTrackView?
    var stallCount: Int
    var stalledSeconds: Double
}

/// One line of the stats.
struct StatRow: Equatable, Identifiable {
    let label: String
    let value: String

    var id: String { label }

    /// The rows to show. One whose value nobody knows is left out.
    ///
    /// A copy of them is made to be pasted in public, so a row holds only what
    /// is named here, and never a title, a file name, an id, an address, or how
    /// long the film is.
    static func rows(for reading: PlaybackReading) -> [StatRow] {
        var rows: [StatRow] = []
        func add(_ label: String, _ value: String?) {
            guard let value, !value.isEmpty else { return }
            rows.append(StatRow(label: label, value: value))
        }
        let measured = reading.measured
        let snapshot = reading.snapshot

        add("Delivery", delivery(of: reading))
        add("Container", reading.source?.container)
        add("Video", video(in: reading))
        add("Audio", audio(in: reading))
        add("Average bit rate", BeamFormat.bitrate(bitsPerSecond: averageBitRate(in: reading)))
        if let dropped = measured.droppedFrames, let total = measured.totalFrames {
            add("Dropped frames", "\(dropped) of \(total)")
        }
        if !snapshot.isExternal {
            add("Buffer", seconds(snapshot.bufferedAhead))
        }
        add(
            "Connection",
            BeamFormat.bitrate(bitsPerSecond: measured.connectionBitsPerSecond.map { UInt64($0) })
        )
        add(
            "Stalls",
            reading.stallCount == 0
                ? "0" : "\(reading.stallCount) (\(seconds(reading.stalledSeconds)))"
        )
        add("Position", BeamFormat.timecode(seconds: snapshot.position))
        return rows
    }

    /// The rows as text to paste into a report.
    static func report(_ rows: [StatRow]) -> String {
        var lines = ["Beam playback stats (Apple)"]
        for row in rows { lines.append("\(row.label): \(row.value)") }
        return lines.joined(separator: "\n")
    }

    private static func delivery(of reading: PlaybackReading) -> String {
        if reading.snapshot.isExternal { return "Original file, on another device" }
        return switch reading.engine {
        case .avPlayer: "Original file, opened by the system player"
        case .sampleBuffer: "Original streams, read by Beam"
        }
    }

    private static func video(in reading: PlaybackReading) -> String {
        let measured = reading.measured
        let described = reading.isFirstPart ? reading.source : nil
        var parts: [String] = []
        if let codec = measured.videoCodec ?? described?.videoCodec { parts.append(codec) }
        let width = measured.width ?? described?.width.map { Int($0) }
        let height = measured.height ?? described?.height.map { Int($0) }
        if let width, let height { parts.append("\(width)x\(height)") }
        if let rate = measured.frameRate { parts.append(String(format: "%.1f fps", rate)) }
        if let hdr = described?.hdrFormat { parts.append(hdr) }
        return parts.joined(separator: " · ")
    }

    private static func audio(in reading: PlaybackReading) -> String {
        var parts: [String] = []
        if let codec = reading.measured.audioCodec ?? reading.audio?.codec { parts.append(codec) }
        if let channels = reading.audio?.channels { parts.append("\(channels) ch") }
        return parts.joined(separator: " · ")
    }

    /// The whole of the playing file over its length, rather than what its
    /// video track declares.
    private static func averageBitRate(in reading: PlaybackReading) -> UInt64? {
        guard let source = reading.source else { return nil }
        let part = source.parts.first { $0.fileId == reading.fileId }
        let bytes = part?.sizeBytes ?? source.sizeBytes
        let length = part.map(\.durationSecs) ?? source.durationSecs
        guard let length, length > 0 else { return nil }
        return UInt64(Double(bytes) * 8 / length)
    }

    private static func seconds(_ value: Double) -> String {
        String(format: "%.1f s", value)
    }
}

/// What playback is doing, over the picture, read anew every second for as
/// long as it is there.
struct StatsPanel: View {
    let model: PlayerModel
    @State private var rows: [StatRow] = []
    @State private var hasCopied = false

    var body: some View {
        VStack(alignment: .leading, spacing: BeamTheme.Spacing.tight) {
            HStack(spacing: BeamTheme.Spacing.compact) {
                Text("Stats for nerds").font(.caption.bold())
                Button(hasCopied ? "Copied" : "Copy") {
                    Self.copy(StatRow.report(model.statRows()))
                    hasCopied = true
                }
                .accessibilityLabel(hasCopied ? "Stats copied" : "Copy stats")
                Button("Close") { model.isStatsOpen = false }
                    .accessibilityLabel("Close stats")
            }
            .font(.caption)
            // As tall as its lines, and scrolled where the screen is shorter.
            ViewThatFits(in: .vertical) {
                lines
                ScrollView { lines }
            }
        }
        .padding(BeamTheme.Spacing.small)
        .foregroundStyle(.white)
        // A solid plate, as behind subtitles: the numbers have to be readable
        // over any picture.
        .background(.black.opacity(0.75), in: RoundedRectangle(cornerRadius: 8))
        .frame(maxWidth: 360, alignment: .leading)
        .padding(.horizontal, BeamTheme.Spacing.regular)
        // Clear of the title above and the seek bar below.
        .padding(.top, 80)
        .padding(.bottom, 160)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task {
            while !Task.isCancelled {
                rows = model.statRows()
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    private var lines: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(rows) { row in
                HStack(alignment: .firstTextBaseline, spacing: BeamTheme.Spacing.small) {
                    Text(row.label).foregroundStyle(.white.opacity(0.7))
                    Text(row.value).monospacedDigit()
                }
                .accessibilityElement(children: .combine)
            }
        }
        .font(.caption)
    }

    private static func copy(_ text: String) {
        #if os(iOS)
        UIPasteboard.general.string = text
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }
}
