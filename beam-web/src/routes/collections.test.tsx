import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type Schemas = components["schemas"];

const MATRIX: Schemas["Collection"] = {
	id: "matrix",
	name: "The Matrix Collection",
	poster_url: "/v1/artwork/collection/matrix/poster",
	backdrop_url: null,
	movie_count: 2,
};

const film = (id: string, original: string, year: number) =>
	factory.movie({
		id,
		title: { original, localized: null, alternatives: [] },
		year,
	});

describe("/collections", () => {
	it("lists each collection with its picture, or its name where it has none", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/collections`, () =>
				HttpResponse.json<Schemas["CollectionConnection"]>(
					factory.countedConnection([
						MATRIX,
						{ id: "solo", name: "Solo Collection", movie_count: 1 },
					]),
				),
			),
		);
		renderRoute("/collections");

		const pictured = await screen.findByRole("link", { name: /The Matrix/ });
		expect(pictured).toHaveAttribute("href", "/collections/matrix");
		expect(
			within(pictured).getByRole("img", { name: MATRIX.name }),
		).toHaveAttribute("src", `${BASE_URL}${MATRIX.poster_url}`);
		expect(pictured).toHaveTextContent("2 films");

		const bare = screen.getByRole("link", { name: /Solo Collection/ });
		expect(within(bare).queryByRole("img")).not.toBeInTheDocument();
		expect(bare).toHaveTextContent("1 film");
	});

	it("loads the next page from where the last one ended", async () => {
		const requests = recordRequests();
		server.use(
			http.get(`${BASE_URL}/v1/collections`, ({ request }) =>
				HttpResponse.json(
					new URL(request.url).searchParams.has("after")
						? factory.countedConnection([
								{ id: "z", name: "Zorro Collection", movie_count: 2 },
							])
						: factory.countedConnection([MATRIX], {
								has_next_page: true,
								end_cursor: "cursor-1",
							}),
				),
			),
		);
		renderRoute("/collections");
		await userEvent.click(
			await screen.findByRole("button", { name: "Load more" }),
		);

		await screen.findByRole("link", { name: /Zorro/ });
		expect(screen.getByRole("link", { name: /The Matrix/ })).toBeVisible();
		expect(
			requests
				.matching("GET", "/v1/collections")
				.map(({ query }) => query.get("after")),
		).toEqual([null, "cursor-1"]);
	});

	it("says so when there are none", async () => {
		renderRoute("/collections");
		expect(await screen.findByText(/No collections yet/)).toBeVisible();
	});

	it("explains a failure and asks again on request", async () => {
		server.use(
			http.get(
				`${BASE_URL}/v1/collections`,
				() => problem(500, "secret", "#internal"),
				{ once: true },
			),
		);
		renderRoute("/collections");
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"Failed to load collections",
		);
		await userEvent.click(screen.getByRole("button", { name: "Try again" }));
		expect(await screen.findByText(/No collections yet/)).toBeVisible();
	});
});

describe("/collections/$id", () => {
	it("lists the films in the order the server gives, release order", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/collections/matrix`, () =>
				HttpResponse.json<Schemas["CollectionDetail"]>({
					id: "matrix",
					name: MATRIX.name,
					backdrop_url: "/v1/artwork/collection/matrix/backdrop",
					movies: [
						film("m1", "The Matrix", 1999),
						film("m2", "Reloaded", 2003),
						film("m3", "Animatrix", 2003),
					],
				}),
			),
		);
		const { container } = renderRoute("/collections/matrix");

		await screen.findByRole("heading", { level: 1, name: MATRIX.name });
		expect(document.title).toBe(`${MATRIX.name} · Beam`);
		expect(
			within(screen.getByRole("list", { name: "Films" }))
				.getAllByRole("link")
				.map((link) => link.getAttribute("href")),
		).toEqual(["/media/m1", "/media/m2", "/media/m3"]);
		expect(container.querySelector("main img, img[alt='']")).toHaveAttribute(
			"src",
			`${BASE_URL}/v1/artwork/collection/matrix/backdrop`,
		);
	});

	it("shows one with no picture without a broken one", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/collections/matrix`, () =>
				HttpResponse.json<Schemas["CollectionDetail"]>({
					id: "matrix",
					name: MATRIX.name,
					movies: [film("m1", "The Matrix", 1999)],
				}),
			),
		);
		renderRoute("/collections/matrix");
		await screen.findByRole("heading", { level: 1, name: MATRIX.name });
		expect(screen.getByText("1 film, in release order")).toBeVisible();
		expect(document.querySelector("img")).toBeNull();
	});

	it("says one hidden from the viewer is not found", async () => {
		renderRoute("/collections/hidden");
		expect(
			await screen.findByRole("heading", { name: "Collection not found" }),
		).toBeVisible();
		expect(screen.getByRole("link", { name: "Explore titles" })).toBeVisible();
	});
});
