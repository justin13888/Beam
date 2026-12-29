import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// Something a paged list holds, told from the rest by its id.
public protocol ListedItem: Sendable {
    /// Stable identity.
    var id: String { get }
}

extension CollectionSummary: ListedItem {}
extension PersonSummary: ListedItem {}

/// One page of a list, as the server sends it.
public struct ListPage<Item: ListedItem>: Sendable {
    let items: [Item]
    let endCursor: String?
    let hasNextPage: Bool
}

/// A list fetched a page at a time, and searched where its source can be.
@MainActor
@Observable
public final class PagedListModel<Item: ListedItem> {
    /// The rows so far, accumulated across pages.
    public private(set) var results: LoadState<[Item]> = .idle
    /// Whether another page exists.
    public private(set) var hasMore = false
    /// Whether a further page is in flight.
    public private(set) var isLoadingMore = false

    /// The current search text.
    public var searchText = "" {
        didSet {
            guard searchText != oldValue else { return }
            scheduleSearch()
        }
    }

    @ObservationIgnored private let fetchPage:
        @Sendable (_ search: String?, _ after: String?) async throws -> ListPage<Item>
    @ObservationIgnored private let searchDebounce: Duration
    @ObservationIgnored private var cursor: String?
    /// The search the rows answer, which a further page stays within while
    /// another is being typed.
    @ObservationIgnored private var search: String?
    /// Counts first pages asked for, so an answer to a search since replaced
    /// is told from the current one's.
    @ObservationIgnored private var generation = 0

    /// The search or page currently in flight, if any, for a test to await.
    @ObservationIgnored public private(set) var pendingWork: Task<Void, Never>?

    init(
        searchDebounce: Duration = ExploreModel.defaultSearchDebounce,
        fetchPage:
            @escaping @Sendable (_ search: String?, _ after: String?) async throws -> ListPage<Item>
    ) {
        self.searchDebounce = searchDebounce
        self.fetchPage = fetchPage
    }

    /// Load the first page, unless there is one already: coming back from a
    /// page the list led to keeps the place in it.
    public func loadIfNeeded() async {
        if case .idle = results { await load() }
    }

    /// Load the first page.
    public func load() async {
        generation += 1
        let asked = generation
        cursor = nil
        hasMore = false
        isLoadingMore = false
        results = .loading
        let text = searchText.trimmingCharacters(in: .whitespaces)
        search = text.isEmpty ? nil : text
        do {
            let page = try await fetchPage(search, nil)
            guard asked == generation else { return }
            results = .loaded(page.items)
            cursor = page.endCursor
            hasMore = page.hasNextPage
        } catch {
            guard asked == generation else { return }
            // A screen left before its answer came asks again when it is back.
            results = Task.isCancelled ? .idle : .failed(BeamFailure.from(error).message)
        }
    }

    /// Fetch the next page, if there is one.
    public func loadMore() {
        guard hasMore, !isLoadingMore, let cursor else { return }
        isLoadingMore = true
        let asked = generation
        pendingWork = Task { [weak self] in await self?.append(after: cursor, asked: asked) }
    }

    private func append(after: String, asked: Int) async {
        let page = try? await fetchPage(search, after)
        guard asked == generation else { return }
        isLoadingMore = false
        // A failed next page keeps what is already on screen, and the last
        // row asks again when it next appears.
        guard let page else { return }
        let existing = results.value ?? []
        // The list can shift between two pages and repeat a row.
        let known = Set(existing.map(\.id))
        results = .loaded(existing + page.items.filter { !known.contains($0.id) })
        cursor = page.endCursor
        hasMore = page.hasNextPage
    }

    private func scheduleSearch() {
        pendingWork?.cancel()
        pendingWork = Task { [weak self, searchDebounce] in
            try? await Task.sleep(for: searchDebounce)
            guard !Task.isCancelled else { return }
            await self?.load()
        }
    }
}

extension PagedListModel where Item == CollectionSummary {
    /// The collections the viewer's films are in.
    public static func collections(
        in catalog: any CatalogRepository
    ) -> PagedListModel<CollectionSummary> {
        PagedListModel { _, after in
            let page = try await catalog.collections(first: BrowseQuery.pageSize, after: after)
            return ListPage(
                items: page.items,
                endCursor: page.endCursor,
                hasNextPage: page.hasNextPage
            )
        }
    }
}

extension PagedListModel where Item == PersonSummary {
    /// The people the viewer's titles credit.
    public static func people(
        in catalog: any CatalogRepository,
        searchDebounce: Duration = ExploreModel.defaultSearchDebounce
    ) -> PagedListModel<PersonSummary> {
        PagedListModel(searchDebounce: searchDebounce) { search, after in
            let page = try await catalog.people(
                query: search,
                first: BrowseQuery.pageSize,
                after: after
            )
            return ListPage(
                items: page.items,
                endCursor: page.endCursor,
                hasNextPage: page.hasNextPage
            )
        }
    }
}
