import BeamCore
import BeamDesignSystem
import BeamFFI
import BeamModel
import BeamUI
import SwiftUI

/// One collection's page: its films, in release order, as the server lists
/// them.
public struct CollectionScreen: View {
    @State private var model: LinkedPageModel<CollectionDetail>
    private let onOpenTitle: (String) -> Void

    /// Build the screen over a model.
    public init(
        model: LinkedPageModel<CollectionDetail>,
        onOpenTitle: @escaping (String) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.onOpenTitle = onOpenTitle
    }

    public var body: some View {
        LinkedPage(model: model) { collection in
            if let backdrop = collection.backdropUrl {
                BeamArtwork(
                    urlString: backdrop,
                    aspectRatio: BeamTheme.AspectRatio.backdrop,
                    cornerRadius: BeamTheme.Radius.large
                )
            }
            CardGrid {
                ForEach(collection.movies, id: \.id) { film in
                    Button {
                        onOpenTitle(film.id)
                    } label: {
                        MediaCard(film)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .navigationTitle(model.page.value?.name ?? "")
    }
}

/// One person's page: the titles they are in the cast of, then in the crew of.
public struct PersonScreen: View {
    @State private var model: LinkedPageModel<PersonDetail>
    private let onOpenTitle: (String) -> Void

    /// Build the screen over a model.
    public init(
        model: LinkedPageModel<PersonDetail>,
        onOpenTitle: @escaping (String) -> Void
    ) {
        _model = State(wrappedValue: model)
        self.onOpenTitle = onOpenTitle
    }

    public var body: some View {
        LinkedPage(model: model) { person in
            if let portrait = person.profileUrl {
                BeamArtwork(urlString: portrait).frame(width: 140)
            }
            titles("Cast", person.cast)
            titles("Crew", person.crew)
        }
        .navigationTitle(model.page.value?.name ?? "")
    }

    @ViewBuilder
    private func titles(_ heading: String, _ titles: [CreditedTitle]) -> some View {
        if !titles.isEmpty {
            Text(heading)
                .font(BeamTheme.Typography.sectionTitle)
                .accessibilityAddTraits(.isHeader)
            CardGrid {
                ForEach(titles, id: \.id) { title in
                    Button {
                        onOpenTitle(title.id)
                    } label: {
                        MediaCard(
                            title: title.title,
                            subtitle: title.creditLine,
                            artworkURL: title.posterUrl
                        )
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }
}

/// What a linked page holds, or why it holds nothing.
private struct LinkedPage<Value: Sendable, Content: View>: View {
    let model: LinkedPageModel<Value>
    @ViewBuilder let content: (Value) -> Content

    var body: some View {
        page.task { await model.loadIfNeeded() }
    }

    @ViewBuilder
    private var page: some View {
        switch model.page {
        case .idle, .loading:
            BeamStateView(.loading)
        case .failed(let message):
            BeamStateView(.failed(message: message, isRetryable: model.isRetryable)) {
                Task { await model.load() }
            }
        case .loaded(let value):
            ScrollView {
                VStack(alignment: .leading, spacing: BeamTheme.Spacing.loose) {
                    content(value)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(BeamTheme.Spacing.regular)
            }
            .beamScrollEdges()
        }
    }
}

/// Cards in as many columns as fit.
private struct CardGrid<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        LazyVGrid(
            columns: [
                GridItem(
                    .adaptive(minimum: 120, maximum: 180),
                    spacing: BeamTheme.Spacing.regular,
                    alignment: .top
                )
            ],
            spacing: BeamTheme.Spacing.loose
        ) {
            content
        }
    }
}

/// A row of the people a title credits.
struct PeopleRow: View {
    let heading: String
    let people: [CreditedPerson]
    let onOpenPerson: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: BeamTheme.Spacing.compact) {
            Text(heading)
                .font(BeamTheme.Typography.sectionTitle)
                .accessibilityAddTraits(.isHeader)
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: BeamTheme.Spacing.regular) {
                    ForEach(people, id: \.personId) { person in
                        Button {
                            onOpenPerson(person.personId)
                        } label: {
                            MediaCard(
                                title: person.name,
                                subtitle: person.roles.isEmpty
                                    ? nil : person.roles.joined(separator: ", "),
                                artworkURL: person.profileUrl
                            )
                            .frame(width: 120)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .scrollClipDisabled()
        }
    }
}
