import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamUI
import SwiftUI

/// Every collection the viewer's films are in.
public struct CollectionsScreen: View {
    @State private var model: PagedListModel<CollectionSummary>
    private let onOpenCollection: (String) -> Void

    /// Build the screen over a model.
    public init(
        model: PagedListModel<CollectionSummary>,
        onOpenCollection: @escaping (String) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.onOpenCollection = onOpenCollection
    }

    public var body: some View {
        PagedGrid(
            model: model,
            empty: .empty(
                title: "No collections yet",
                message: "Films that belong to a series appear here "
                    + "once their details have been fetched.",
                systemImage: "square.stack"
            ),
            onOpen: onOpenCollection
        ) { collection in
            MediaCard(
                title: collection.name,
                subtitle: collection.movieCount == 1 ? "1 film" : "\(collection.movieCount) films",
                artworkURL: collection.posterUrl
            )
        }
        .navigationTitle("Collections")
    }
}

/// The people the viewer's titles credit, and the search for them.
public struct PeopleScreen: View {
    @State private var model: PagedListModel<PersonSummary>
    private let onOpenPerson: (String) -> Void

    /// Build the screen over a model.
    public init(
        model: PagedListModel<PersonSummary>,
        onOpenPerson: @escaping (String) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.onOpenPerson = onOpenPerson
    }

    public var body: some View {
        PagedGrid(model: model, empty: empty, onOpen: onOpenPerson) { person in
            MediaCard(title: person.name, subtitle: nil, artworkURL: person.profileUrl)
        }
        .navigationTitle("People")
        .searchable(text: $model.searchText, prompt: "Search cast and crew")
    }

    private var empty: BeamStateView.Kind {
        model.searchText.isEmpty
            ? .empty(
                title: "No people yet",
                message: "The cast and crew of your titles appear here "
                    + "once their details have been fetched.",
                systemImage: "person.2"
            )
            : .empty(
                title: "No matches",
                message: "No one by that name is in your libraries.",
                systemImage: "magnifyingglass"
            )
    }
}

/// A paged list as a grid of cards, or why there is none.
private struct PagedGrid<Item: ListedItem, Card: View>: View {
    let model: PagedListModel<Item>
    let empty: BeamStateView.Kind
    let onOpen: (String) -> Void
    @ViewBuilder let card: (Item) -> Card

    var body: some View {
        content.task { await model.loadIfNeeded() }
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
            BeamStateView(empty)
        case .loaded(let items):
            ScrollView {
                LazyVGrid(columns: ExploreScreen.columns, spacing: BeamTheme.Spacing.loose) {
                    ForEach(items, id: \.id) { item in
                        Button {
                            onOpen(item.id)
                        } label: {
                            card(item)
                        }
                        .buttonStyle(.plain)
                        .onAppear {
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
}
