import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type Schemas = components["schemas"];

const PEOPLE: Schemas["Person"][] = [
	{
		id: "carrie",
		name: "Carrie-Anne Moss",
		profile_url: "/v1/artwork/person/carrie/profile",
	},
	{ id: "keanu", name: "Keanu Reeves", profile_url: null },
];

const credited = (
	id: string,
	original: string,
	overrides: Partial<Schemas["CreditedTitle"]> = {},
): Schemas["CreditedTitle"] => ({
	id,
	media_type: "movie",
	title: { original, localized: null, alternatives: [] },
	year: 1999,
	poster_url: null,
	...overrides,
});

describe("/people", () => {
	it("searches by name, with the search in the address", async () => {
		const requests = recordRequests();
		server.use(
			http.get(`${BASE_URL}/v1/people`, ({ request }) => {
				const text = new URL(request.url).searchParams.get("query");
				return HttpResponse.json<Schemas["PersonConnection"]>(
					factory.countedConnection(
						PEOPLE.filter(({ name }) =>
							name.toLowerCase().includes((text ?? "").toLowerCase()),
						),
					),
				);
			}),
		);
		const { getLocation } = renderRoute("/people");

		const pictured = await screen.findByRole("link", { name: /Carrie-Anne/ });
		expect(within(pictured).getByRole("img")).toHaveAttribute(
			"src",
			`${BASE_URL}/v1/artwork/person/carrie/profile`,
		);

		await userEvent.type(
			screen.getByRole("searchbox", { name: "Search people" }),
			"keanu",
		);
		await waitFor(() =>
			expect(
				screen.queryByRole("link", { name: /Carrie-Anne/ }),
			).not.toBeInTheDocument(),
		);
		const bare = screen.getByRole("link", { name: /Keanu Reeves/ });
		expect(bare).toHaveAttribute("href", "/people/keanu");
		expect(within(bare).queryByRole("img")).not.toBeInTheDocument();
		expect(getLocation()).toBe("/people?q=keanu");
		expect(
			requests
				.matching("GET", "/v1/people")
				.map(({ query }) => query.get("query")),
		).toEqual([null, "keanu"]);
	});

	it("says whom it did not find", async () => {
		renderRoute("/people?q=nobody");
		expect(
			await screen.findByText('No one called "nobody" is in your libraries.'),
		).toBeVisible();
	});
});

describe("/people/$id", () => {
	it("lists what they are credited on, each title once with every role", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/people/lana`, () =>
				HttpResponse.json<Schemas["PersonDetail"]>({
					id: "lana",
					name: "Lana Wachowski",
					profile_url: "/v1/artwork/person/lana/profile",
					cast: [
						{
							title: credited("doc", "A Documentary", { year: null }),
							character: "Herself",
							billing_order: 3,
						},
					],
					crew: [
						{
							title: credited("sense8", "Sense8", {
								media_type: "show",
								year: 2015,
								poster_url: "/v1/artwork/show/sense8/poster",
							}),
							job: "Creator",
						},
						{ title: credited("matrix", "The Matrix"), job: "Director" },
						{ title: credited("matrix", "The Matrix"), job: "Writer" },
					],
				}),
			),
		);
		renderRoute("/people/lana");

		await screen.findByRole("heading", { level: 1, name: "Lana Wachowski" });
		expect(document.title).toBe("Lana Wachowski · Beam");
		expect(screen.getByRole("img", { name: "Lana Wachowski" })).toHaveAttribute(
			"src",
			`${BASE_URL}/v1/artwork/person/lana/profile`,
		);
		const section = (name: string) =>
			within(screen.getByRole("region", { name })).getAllByRole("link");
		expect(section("Cast")[0]).toHaveTextContent("Herself");
		const crew = section("Crew");
		expect(crew.map((link) => link.getAttribute("href"))).toEqual([
			"/media/sense8",
			"/media/matrix",
		]);
		expect(crew[1]).toHaveTextContent("1999 · Director, Writer");
	});

	it("shows someone with no picture and only one kind of credit", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/people/keanu`, () =>
				HttpResponse.json<Schemas["PersonDetail"]>({
					id: "keanu",
					name: "Keanu Reeves",
					cast: [{ title: credited("matrix", "The Matrix"), billing_order: 0 }],
					crew: [],
				}),
			),
		);
		renderRoute("/people/keanu");
		await screen.findByRole("heading", { level: 1, name: "Keanu Reeves" });
		expect(document.querySelector("img")).toBeNull();
		expect(
			screen.queryByRole("region", { name: "Crew" }),
		).not.toBeInTheDocument();
	});

	it("says one hidden from the viewer is not found", async () => {
		renderRoute("/people/hidden");
		expect(
			await screen.findByRole("heading", { name: "Person not found" }),
		).toBeVisible();
	});
});

describe("a title's cast and crew", () => {
	function serveMovie(overrides: Partial<factory.MovieMetadata>) {
		server.use(
			http.get(`${BASE_URL}/v1/media/:id`, () =>
				HttpResponse.json({ media_type: "movie", ...factory.movie(overrides) }),
			),
		);
	}

	it("lead to the people, and its collection to the collection", async () => {
		serveMovie({
			collection: { id: "matrix", name: "The Matrix Collection" },
			cast: [
				{
					person_id: "keanu",
					name: "Keanu Reeves",
					character: "Neo",
					billing_order: 0,
				},
				{
					person_id: "keanu",
					name: "Keanu Reeves",
					character: "Thomas Anderson",
					billing_order: 0,
				},
			],
			crew: [
				{ person_id: "lana", name: "Lana Wachowski", job: "Director" },
				{ person_id: "lana", name: "Lana Wachowski", job: "Writer" },
			],
		});
		const { getLocation } = renderRoute("/media/movie-1");

		const cast = await screen.findByRole("region", { name: "Cast" });
		const neo = within(cast).getByRole("link", { name: /Keanu Reeves/ });
		expect(neo).toHaveTextContent("Neo, Thomas Anderson");
		const crew = within(screen.getByRole("region", { name: "Crew" }));
		expect(crew.getAllByRole("link")).toHaveLength(1);
		expect(crew.getByText("Director, Writer")).toBeVisible();
		expect(
			screen.getByRole("link", { name: "The Matrix Collection" }),
		).toHaveAttribute("href", "/collections/matrix");

		await userEvent.click(neo);
		await screen.findByRole("heading", { name: "Person not found" });
		expect(getLocation()).toBe("/people/keanu");
	});

	it("show the leading cast first, and the rest on request", async () => {
		serveMovie({
			cast: Array.from({ length: 13 }, (_, n) => ({
				person_id: `p${n}`,
				name: `Person ${n}`,
				billing_order: n,
			})),
		});
		renderRoute("/media/movie-1");
		const cast = within(await screen.findByRole("region", { name: "Cast" }));
		expect(cast.getAllByRole("link")).toHaveLength(12);
		await userEvent.click(cast.getByRole("button", { name: "Show all 13" }));
		expect(cast.getAllByRole("link")).toHaveLength(13);
		expect(
			screen.queryByRole("region", { name: "Crew" }),
		).not.toBeInTheDocument();
	});
});
