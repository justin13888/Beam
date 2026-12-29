import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// A page a title's page leads to -- a collection's, a person's -- read whole
/// from the server.
@MainActor
@Observable
public final class LinkedPageModel<Value: Sendable> {
    /// What the page shows.
    public private(set) var page: LoadState<Value> = .idle
    /// Whether asking again could end differently after a failure.
    public private(set) var isRetryable = false

    @ObservationIgnored private let notFound: String
    @ObservationIgnored private let fetch: @Sendable () async throws -> Value

    /// - Parameter notFound: what to say of one the server does not have, or
    ///   does not show this viewer: it answers both alike.
    init(notFound: String, fetch: @escaping @Sendable () async throws -> Value) {
        self.notFound = notFound
        self.fetch = fetch
    }

    /// Load the page, unless it is there already.
    public func loadIfNeeded() async {
        if page.value == nil { await load() }
    }

    /// Load the page.
    public func load() async {
        page = .loading
        do {
            page = .loaded(try await fetch())
        } catch {
            let failure = BeamFailure.from(error)
            isRetryable = failure.isRetryable
            // Only the core's `NotFound` carries a detail.
            page = .failed(failure.detail == nil ? failure.message : notFound)
        }
    }
}

extension LinkedPageModel where Value == CollectionDetail {
    /// One collection's page.
    public static func collection(
        _ id: String,
        in catalog: any CatalogRepository
    ) -> LinkedPageModel<CollectionDetail> {
        LinkedPageModel(notFound: "This collection is not in a library you can watch.") {
            try await catalog.collection(id: id)
        }
    }
}

extension LinkedPageModel where Value == PersonDetail {
    /// One person's page.
    public static func person(
        _ id: String,
        in catalog: any CatalogRepository
    ) -> LinkedPageModel<PersonDetail> {
        LinkedPageModel(
            notFound: "This person is not credited on anything in a library you can watch."
        ) {
            try await catalog.person(id: id)
        }
    }
}

extension CreditedTitle {
    /// The line under a title on a person's page: its year, then what they
    /// did on it.
    var creditLine: String? {
        var parts: [String] = []
        if let year { parts.append(String(year)) }
        if !roles.isEmpty { parts.append(roles.joined(separator: ", ")) }
        return parts.isEmpty ? nil : parts.joined(separator: " \u{00B7} ")
    }
}
