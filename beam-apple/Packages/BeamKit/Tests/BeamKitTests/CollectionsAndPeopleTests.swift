import BeamCore
import BeamFFI
import BeamModel
import BeamTesting
import Foundation
import Testing

@testable import BeamDetail
@testable import BeamExplore

/// Browsing collections and people, and the pages they lead to (issue #723).
@MainActor
@Suite("Collections and people")
struct CollectionsAndPeopleTests {
    private func catalog(pageSize: Int = .max) -> FakeCatalogRepository {
        let catalog = FakeCatalogRepository()
        catalog.setPeople(
            [
                Fixtures.person(id: "c", name: "Joseph Cotten"),
                Fixtures.person(id: "v", name: "Alida Valli"),
                Fixtures.person(id: "w", name: "Joseph Losey"),
            ],
            pageSize: pageSize
        )
        catalog.setCollections([Fixtures.collection()])
        return catalog
    }

    private func names(_ model: PagedListModel<PersonSummary>) -> [String]? {
        model.results.value?.map(\.name)
    }

    @Test("everyone is listed until a name is typed, which is searched for once")
    func searchesPeople() async {
        let catalog = catalog()
        let model = PagedListModel<PersonSummary>.people(in: catalog, searchDebounce: .zero)
        await model.load()
        #expect(names(model)?.count == 3)

        model.searchText = "jos"
        model.searchText = " joseph "
        await model.pendingWork?.value

        #expect(names(model) == ["Joseph Cotten", "Joseph Losey"])
        #expect(catalog.peopleQueries() == [nil, "joseph"])
    }

    @Test("a further page follows the last, and a failed one loses nothing")
    func pagesPeople() async {
        let catalog = catalog(pageSize: 2)
        let model = PagedListModel<PersonSummary>.people(in: catalog)
        await model.load()
        #expect(model.hasMore)

        catalog.fail(with: BeamFailure(message: "offline", isRetryable: true))
        model.loadMore()
        await model.pendingWork?.value
        #expect(names(model) == ["Joseph Cotten", "Alida Valli"])

        catalog.fail(with: nil)
        model.loadMore()
        await model.pendingWork?.value
        #expect(names(model) == ["Joseph Cotten", "Alida Valli", "Joseph Losey"])
        #expect(!model.hasMore)
    }

    @Test("coming back to a list keeps it as it was")
    func listIsKept() async {
        let catalog = catalog()
        let model = PagedListModel<PersonSummary>.people(in: catalog)

        await model.loadIfNeeded()
        await model.loadIfNeeded()

        #expect(catalog.peopleQueries().count == 1)
    }

    @Test("a collection with no picture is listed with how many films it holds")
    func listsCollections() async {
        let model = PagedListModel<CollectionSummary>.collections(in: catalog())

        await model.load()

        let listed = model.results.value?.first
        #expect(listed?.movieCount == 1)
        #expect(listed?.posterUrl == nil)
    }

    @Test("a collection's films keep the server's order")
    func opensCollection() async {
        let catalog = FakeCatalogRepository()
        let films = [
            Fixtures.movie(id: "b", title: "Zulu", year: 1964),
            Fixtures.movie(id: "a", title: "Alfie", year: 1966),
        ]
        catalog.setCollections([Fixtures.collection(id: "c", movies: films)])
        let model = LinkedPageModel<CollectionDetail>.collection("c", in: catalog)

        await model.load()

        #expect(model.page.value?.movies.map(\.id) == ["b", "a"])
    }

    @Test("a person with no portrait is shown with their credits")
    func opensPerson() async throws {
        let model = LinkedPageModel<PersonDetail>.person("c", in: catalog())

        await model.load()

        let person = try #require(model.page.value)
        #expect(person.profileUrl == nil)
        #expect(person.cast.first?.creditLine == "1949 \u{00B7} Harry Lime")
    }

    @Test("one hidden from the viewer is said not to be there, with nothing to retry")
    func hiddenPages() async {
        let person = LinkedPageModel<PersonDetail>.person("hidden", in: catalog())
        let collection = LinkedPageModel<CollectionDetail>.collection("hidden", in: catalog())

        await person.load()
        await collection.load()

        #expect(
            person.page.failure
                == "This person is not credited on anything in a library you can watch."
        )
        #expect(collection.page.failure == "This collection is not in a library you can watch.")
        #expect(!person.isRetryable)
        #expect(!collection.isRetryable)
    }

    @Test("a page that could not be reached can be asked for again")
    func retriesPage() async {
        let catalog = catalog()
        catalog.fail(with: BeamFailure(message: "offline", isRetryable: true))
        let model = LinkedPageModel<PersonDetail>.person("c", in: catalog)
        await model.load()
        #expect(model.page.failure == "offline")
        #expect(model.isRetryable)

        catalog.fail(with: nil)
        await model.load()

        #expect(model.page.value?.name == "Joseph Cotten")
    }

    @Test("a film's page knows its collection and the people it credits")
    func filmLeadsOn() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(
            .movie(
                summary: Fixtures.movie(),
                cast: [Fixtures.credited()],
                crew: [Fixtures.credited(id: "person-2", name: "Carol Reed", roles: ["Director"])],
                collection: CollectionRef(id: "c", name: "The Vienna Collection")
            ),
            for: "movie-1"
        )
        let model = DetailModel(
            mediaId: "movie-1",
            catalog: catalog,
            playback: FakePlaybackRepository(),
            quality: .best,
            network: FakeNetwork()
        )

        await model.load()

        #expect(model.cast.map(\.personId) == ["person-1"])
        #expect(model.crew.map(\.name) == ["Carol Reed"])
        #expect(model.collection?.id == "c")
    }
}
