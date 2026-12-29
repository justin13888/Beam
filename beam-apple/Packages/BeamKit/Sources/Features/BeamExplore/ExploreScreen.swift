import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamUI
import SwiftUI

/// Browse and search the whole catalogue.
public struct ExploreScreen: View {
    @State private var model: ExploreModel
    private let title: String
    private let onOpenTitle: (String) -> Void
    private let onOpenCollections: (() -> Void)?
    private let onOpenPeople: (() -> Void)?

    /// Build the screen over a model.
    ///
    /// `onOpenCollections` and `onOpenPeople` are the other ways into the
    /// catalogue, offered where it is the whole of it and not one library.
    public init(
        model: ExploreModel,
        title: String = "Explore",
        onOpenTitle: @escaping (String) -> Void,
        onOpenCollections: (() -> Void)? = nil,
        onOpenPeople: (() -> Void)? = nil
    ) {
        _model = State(wrappedValue: model)
        self.title = title
        self.onOpenTitle = onOpenTitle
        self.onOpenCollections = onOpenCollections
        self.onOpenPeople = onOpenPeople
    }

    static let columns = [
        GridItem(.adaptive(minimum: 120, maximum: 180), spacing: BeamTheme.Spacing.regular)
    ]

    public var body: some View {
        content
            .navigationTitle(title)
            .searchable(text: $model.searchText, prompt: "Search titles")
            .toolbar {
                browseButtons
                filterMenu
            }
            .task { await model.load() }
    }

    @ViewBuilder
    private var content: some View {
        switch model.results {
        case .idle, .loading:
            BeamStateView(.loading)
        case .failed(let message):
            BeamStateView(.failed(message: message, isRetryable: true)) {
                Task { await model.load() }
            }
        case .loaded(let items) where items.isEmpty:
            BeamStateView(
                .empty(
                    title: "Nothing found",
                    message: "Try a different search or clear the filters.",
                    systemImage: "magnifyingglass"
                )
            )
        case .loaded(let items):
            ScrollView {
                LazyVGrid(columns: Self.columns, spacing: BeamTheme.Spacing.loose) {
                    ForEach(items, id: \.id) { item in
                        Button {
                            onOpenTitle(item.id)
                        } label: {
                            MediaCard(item)
                        }
                        .buttonStyle(.plain)
                        .onAppear {
                            // Prefetch when the last card appears rather than
                            // on a scroll-offset threshold: the offset is
                            // wrong on every layout the grid can adapt to.
                            if item.id == items.last?.id { model.loadMore() }
                        }
                    }
                }
                .padding(BeamTheme.Spacing.regular)

                if model.isLoadingMore {
                    ProgressView().padding()
                }
            }
            .beamScrollEdges()
        }
    }

    @ToolbarContentBuilder
    private var browseButtons: some ToolbarContent {
        if let onOpenCollections {
            ToolbarItem {
                Button("Collections", systemImage: "square.stack", action: onOpenCollections)
            }
        }
        if let onOpenPeople {
            ToolbarItem {
                Button("People", systemImage: "person.2", action: onOpenPeople)
            }
        }
    }

    @ToolbarContentBuilder
    private var filterMenu: some ToolbarContent {
        ToolbarItem {
            Menu {
                Picker("Type", selection: $model.mediaType) {
                    Text("All").tag(MediaTypeFilter?.none)
                    Text("Films").tag(MediaTypeFilter?.some(.movie))
                    Text("Shows").tag(MediaTypeFilter?.some(.show))
                }
                Picker("Genre", selection: $model.genre) {
                    Text("All genres").tag(String?.none)
                    ForEach(model.genres, id: \.self) { genre in
                        Text(genre).tag(String?.some(genre))
                    }
                }
                languagePicker(
                    "Audio language",
                    unset: "Any audio",
                    languages: model.languages.audio,
                    selection: $model.audioLanguage
                )
                languagePicker(
                    "Subtitle language",
                    unset: "Any subtitles",
                    languages: model.languages.subtitle,
                    selection: $model.subtitleLanguage
                )
                Picker("Sort by", selection: $model.sortBy) {
                    Text("Title").tag(MediaSortField.title)
                    Text("Year").tag(MediaSortField.year)
                    Text("Rating").tag(MediaSortField.rating)
                    Text("Recently added").tag(MediaSortField.dateAdded)
                    Text("Runtime").tag(MediaSortField.runtime)
                }
                Picker("Order", selection: $model.sortOrder) {
                    Text("Ascending").tag(BeamSortOrder.ascending)
                    Text("Descending").tag(BeamSortOrder.descending)
                }
            } label: {
                Label("Filter", systemImage: "line.3.horizontal.decrease")
            }
        }
    }

    /// One language filter, left out while there is no language to choose.
    @ViewBuilder
    private func languagePicker(
        _ title: LocalizedStringKey,
        unset: LocalizedStringKey,
        languages: [String],
        selection: Binding<String?>
    ) -> some View {
        if !languages.isEmpty {
            Picker(title, selection: selection) {
                Text(unset).tag(String?.none)
                ForEach(languages.sorted { name(of: $0) < name(of: $1) }, id: \.self) { tag in
                    Text(name(of: tag)).tag(String?.some(tag))
                }
            }
        }
    }

    private func name(of tag: String) -> String {
        BeamFormat.language(code: tag) ?? tag
    }
}
