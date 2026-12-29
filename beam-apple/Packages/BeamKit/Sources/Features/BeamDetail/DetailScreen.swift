import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamUI
import SwiftUI

/// One title's page.
public struct DetailScreen: View {
    @State private var model: DetailModel
    private let playbacksFinished: Int
    private let onPlay: (PlaybackRequest, _ isSourcePicked: Bool) -> Void
    private let onDownload: (String, String) -> Void
    private let onOpenPerson: (String) -> Void
    private let onOpenCollection: (String) -> Void

    /// Build the screen over a model.
    ///
    /// - Parameters:
    ///   - playbacksFinished: changes each time a player closes, when the page
    ///     is read again for the viewer's new place.
    ///   - onPlay: plays a request, saying whether the viewer chose the file.
    public init(
        model: DetailModel,
        playbacksFinished: Int,
        onPlay: @escaping (PlaybackRequest, _ isSourcePicked: Bool) -> Void,
        onDownload: @escaping (String, String) -> Void,
        onOpenPerson: @escaping (String) -> Void,
        onOpenCollection: @escaping (String) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.playbacksFinished = playbacksFinished
        self.onPlay = onPlay
        self.onDownload = onDownload
        self.onOpenPerson = onOpenPerson
        self.onOpenCollection = onOpenCollection
    }

    public var body: some View {
        content
            .navigationTitle(model.summary?.title ?? "")
            #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
            #endif
            .task { await model.refresh() }
            .onChange(of: playbacksFinished) {
                Task { await model.refresh() }
            }
            .alert(
                "Something went wrong",
                isPresented: .constant(model.actionMessage != nil),
                presenting: model.actionMessage
            ) { _ in
                Button("OK") { model.actionMessage = nil }
            } message: { message in
                Text(message)
            }
    }

    @ViewBuilder
    private var content: some View {
        switch model.detail {
        case .idle, .loading:
            BeamStateView(.loading)
        case .failed(let message):
            BeamStateView(.failed(message: message, isRetryable: true)) {
                Task { await model.load() }
            }
        case .loaded:
            ScrollView {
                VStack(alignment: .leading, spacing: BeamTheme.Spacing.loose) {
                    hero
                    actions
                    overview
                    if let collection = model.collection {
                        Button("Part of \(collection.name)", systemImage: "square.stack") {
                            onOpenCollection(collection.id)
                        }
                        .buttonStyle(.glass)
                    }
                    if !model.seasons.isEmpty { episodes }
                    if !model.cast.isEmpty {
                        PeopleRow(heading: "Cast", people: model.cast, onOpenPerson: onOpenPerson)
                    }
                    if !model.crew.isEmpty {
                        PeopleRow(heading: "Crew", people: model.crew, onOpenPerson: onOpenPerson)
                    }
                    if !model.sources.isEmpty {
                        SourcePicker(
                            sources: model.sources,
                            selection: model.selection,
                            chosenFileId: model.chosenFileId,
                            isMeasuring: model.isMeasuringLink,
                            onMeasure: model.canMeasureLink
                                ? { Task { await model.measureLink() } } : nil,
                            onChoose: model.choose(fileId:)
                        )
                    }
                }
                .padding(BeamTheme.Spacing.regular)
            }
            .beamScrollEdges()
        }
    }

    @ViewBuilder
    private var hero: some View {
        if let summary = model.summary {
            ZStack(alignment: .bottomLeading) {
                BeamArtwork(
                    urlString: summary.backdropUrl ?? summary.posterUrl,
                    aspectRatio: BeamTheme.AspectRatio.backdrop,
                    cornerRadius: BeamTheme.Radius.large
                )
                // The artwork extends under the surrounding chrome rather than
                // stopping at a hard edge, which is what makes the glass above
                // it read as floating over the picture.
                .backgroundExtensionEffect()

                VStack(alignment: .leading, spacing: BeamTheme.Spacing.small) {
                    Text(summary.title)
                        .font(BeamTheme.Typography.screenTitle)
                    HStack(spacing: BeamTheme.Spacing.small) {
                        if let year = summary.year { BeamBadge(String(year)) }
                        if let runtime = summary.runtimeMinutes {
                            BeamBadge(BeamFormat.duration(seconds: Double(runtime) * 60))
                        }
                        if let rating = summary.tmdbRating {
                            BeamBadge("\(rating)%", systemImage: "star.fill", emphasis: .positive)
                        }
                        if summary.played {
                            BeamBadge("Watched", systemImage: "checkmark")
                        }
                    }
                }
                .padding(BeamTheme.Spacing.regular)
            }
        }
    }

    @ViewBuilder
    private var actions: some View {
        BeamGlassGroup {
            HStack(spacing: BeamTheme.Spacing.compact) {
                Button {
                    play(model.playbackRequest())
                } label: {
                    Label(model.canResume ? "Resume" : "Play", systemImage: "play.fill")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.glassProminent)
                .disabled(!model.hasPlayableSource)

                if model.canResume {
                    Button {
                        play(model.playbackRequest(fromBeginning: true))
                    } label: {
                        Label("Play from beginning", systemImage: "arrow.counterclockwise")
                            .labelStyle(.iconOnly)
                    }
                    .buttonStyle(.glass)
                    .disabled(!model.hasPlayableSource)
                }

                if let summary = model.summary {
                    watchedButton(
                        "title",
                        id: summary.id,
                        isWatched: summary.played
                    )
                }

                Button {
                    if let fileId = model.effectiveFileId, let summary = model.summary {
                        onDownload(fileId, summary.title)
                    }
                } label: {
                    Label("Download", systemImage: "arrow.down.circle")
                }
                .buttonStyle(.glass)
                .disabled(model.effectiveFileId == nil)
            }
        }

        if let reason = model.unplayableReason {
            Label(reason, systemImage: "exclamationmark.triangle")
                .font(.footnote)
                .foregroundStyle(BeamTheme.Colors.caution)
        }
    }

    private func play(_ request: PlaybackRequest?) {
        if let request { onPlay(request, model.isSourcePicked) }
    }

    /// Marks something watched, or unwatched where it already is.
    private func watchedButton(_ subject: String, id: String, isWatched: Bool) -> some View {
        Button {
            Task { await model.setWatched(!isWatched, id: id) }
        } label: {
            Label(
                "Mark \(subject) \(isWatched ? "unwatched" : "watched")",
                systemImage: isWatched ? "checkmark.circle.fill" : "checkmark.circle"
            )
            .labelStyle(.iconOnly)
        }
        .buttonStyle(.glass)
    }

    @ViewBuilder
    private var overview: some View {
        if let description = model.summary?.description, !description.isEmpty {
            Text(description).font(.body)
        }
        if let genres = model.summary?.genres, !genres.isEmpty {
            HStack(spacing: BeamTheme.Spacing.small) {
                ForEach(genres, id: \.self) { BeamBadge($0) }
            }
        }
    }

    @ViewBuilder
    private var episodes: some View {
        VStack(alignment: .leading, spacing: BeamTheme.Spacing.compact) {
            HStack(spacing: BeamTheme.Spacing.compact) {
                Picker("Season", selection: $model.selectedSeason) {
                    ForEach(model.seasons, id: \.seasonNumber) { season in
                        Text("Season \(season.seasonNumber)").tag(season.seasonNumber)
                    }
                }
                .pickerStyle(.menu)

                if let season = model.season {
                    Text("\(season.watchedEpisodeCount) of \(season.episodes.count) watched")
                        .font(.caption)
                        .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
                    Spacer()
                    watchedButton("season", id: season.id, isWatched: season.played)
                }
            }

            ForEach(model.episodesInSelectedSeason, id: \.id) { episode in
                HStack(spacing: BeamTheme.Spacing.compact) {
                    Button {
                        // The versions listed here are not an episode's, so a
                        // choice among them says nothing about its file.
                        if let request = model.playbackRequest(for: episode) {
                            onPlay(request, false)
                        }
                    } label: {
                        EpisodeRow(episode: episode)
                    }
                    .buttonStyle(.plain)
                    // An episode with no indexed file cannot play. Disabling
                    // the row says so before the tap, where a failure
                    // afterwards would look like the app losing the file.
                    .disabled(episode.fileId == nil)

                    watchedButton(
                        "episode \(episode.episodeNumber)",
                        id: episode.id,
                        isWatched: episode.played
                    )
                }
            }
        }
    }
}

/// One episode in a season.
struct EpisodeRow: View {
    let episode: EpisodeSummary

    var body: some View {
        HStack(spacing: BeamTheme.Spacing.compact) {
            BeamArtwork(
                urlString: episode.thumbnailUrl,
                aspectRatio: BeamTheme.AspectRatio.backdrop
            )
            .frame(width: 120)

            VStack(alignment: .leading, spacing: BeamTheme.Spacing.tight) {
                Text("\(episode.episodeNumber). \(episode.title)")
                    .font(.headline)
                    .lineLimit(2)
                if let duration = episode.durationSecs {
                    Text(BeamFormat.duration(seconds: duration))
                        .font(.caption)
                        .foregroundStyle(BeamTheme.Colors.onGlassSecondary)
                }
                if episode.fileId == nil {
                    BeamBadge("Not indexed", emphasis: .unavailable)
                }
            }
            Spacer()
        }
        .accessibilityElement(children: .combine)
    }
}
