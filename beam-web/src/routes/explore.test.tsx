import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import { env } from "@/env";
import * as factory from "@/test/factories";
import {
	BASE_URL,
	meAdminHandler,
	meUnauthenticatedHandler,
} from "@/test/handlers";
import { renderRoute, waitForRouter } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type MediaConnection = components["schemas"]["MediaConnection"];
type MediaMetadata = components["schemas"]["MediaMetadata"];

function movieItem(id: string, title: string): MediaMetadata {
	return {
		media_type: "movie",
		...factory.movie({
			id,
			title: { original: title, localized: null, alternatives: [] },
			year: 2000,
		}),
	};
}

function showItem(
	id: string,
	title: string,
	seasons: { poster_url: string | null }[],
): MediaMetadata {
	return {
		media_type: "show",
		...factory.show({
			id,
			title: { original: title, localized: null, alternatives: [] },
			year: 2010,
			seasons: seasons.map((s, i) =>
				factory.season({
					id: `${id}-season-${i}`,
					season_number: i,
					poster_url: s.poster_url,
				}),
			),
		}),
	};
}

function connectionPage(
	items: MediaMetadata[],
	{ hasNext, endCursor }: { hasNext: boolean; endCursor?: string },
): MediaConnection {
	return factory.connection(items, {
		has_next_page: hasNext,
		end_cursor: endCursor ?? null,
	});
}

const emptyPage = connectionPage([], { hasNext: false });

/**
 * Serve the genre list and a queue of media pages, in order (the last page
 * repeats once the queue drains).
 */
function serveExplore({
	genres = [] as string[],
	mediaPages = [emptyPage] as MediaConnection[],
} = {}) {
	const queue = [...mediaPages];
	server.use(
		http.get(`${BASE_URL}/v1/genres`, () =>
			HttpResponse.json<components["schemas"]["GenreConnection"]>(
				factory.connection(genres),
			),
		),
		http.get(`${BASE_URL}/v1/media`, () =>
			HttpResponse.json(queue.length > 1 ? queue.shift() : queue[0]),
		),
	);
}

/** Query parameters of the media requests made so far, oldest first. */
function mediaQueries(requests: ReturnType<typeof recordRequests>) {
	return requests.matching("GET", "/v1/media").map((r) => r.query);
}

describe("/explore", () => {
	it("redirects to login when the session is not authenticated", async () => {
		server.use(meUnauthenticatedHandler);

		const { getLocation } = renderRoute("/explore");
		await waitForRouter();

		await waitFor(() =>
			expect(getLocation()).toBe("/login?redirect=%2Fexplore"),
		);
	});

	it("composes the URL search state into the GET /v1/media query string", async () => {
		const requests = recordRequests();
		serveExplore({ genres: ["Action"] });
		renderRoute(
			"/explore?q=matrix&mediaType=movie&genre=Action&yearFrom=1990&yearTo=2001&minRating=8&sortBy=rating&sortOrder=desc",
		);

		await waitFor(() =>
			expect(mediaQueries(requests).length).toBeGreaterThan(0),
		);
		const query = mediaQueries(requests)[0];

		expect(query.get("first")).toBe("48");
		expect(query.get("sort_by")).toBe("rating");
		expect(query.get("sort_order")).toBe("desc");
		expect(query.get("query")).toBe("matrix");
		expect(query.get("media_type")).toBe("movie");
		expect(query.get("genre")).toBe("Action");
		expect(query.get("year_from")).toBe("1990");
		expect(query.get("year_to")).toBe("2001");
		// minRating is 0-10, the scale the API takes it on.
		expect(query.get("min_rating")).toBe("8");
		// Every library: an id sent as "undefined" would match none.
		expect(query.has("library_id")).toBe(false);
		// An unset cursor must be absent, not the string "undefined".
		expect(query.has("after")).toBe(false);
	});

	it("renders artwork from the API origin, not the app's", async () => {
		serveExplore({
			mediaPages: [
				connectionPage(
					[
						showItem("s1", "Severance", [
							{ poster_url: "/v1/artwork/season/abc/poster" },
						]),
					],
					{ hasNext: false, endCursor: "cursor-1" },
				),
			],
		});
		renderRoute("/explore");

		const poster = await screen.findByRole("img", { name: "Severance" });
		// The server sends a relative path; an unresolved `<img src>` would
		// resolve it against the app origin and 404 in development, where the
		// two are different ports.
		const src = new URL(poster.getAttribute("src") as string);
		expect(src.origin).toBe(new URL(env.C_STREAM_SERVER_URL).origin);
		expect(src.origin).not.toBe(window.location.origin);
		expect(src.pathname).toBe("/v1/artwork/season/abc/poster");
	});

	it("defaults to alphabetical title sort when browsing without a query", async () => {
		const requests = recordRequests();
		serveExplore();
		renderRoute("/explore");

		await waitFor(() =>
			expect(mediaQueries(requests).length).toBeGreaterThan(0),
		);
		const query = mediaQueries(requests)[0];
		expect(query.get("sort_by")).toBe("title");
		expect(query.get("sort_order")).toBe("asc");
	});

	it("loads the next page with the previous end_cursor and hides the button on the last page", async () => {
		const requests = recordRequests();
		serveExplore({
			mediaPages: [
				connectionPage(
					[movieItem("m1", "Movie One"), movieItem("m2", "Movie Two")],
					{ hasNext: true, endCursor: "cursor-2" },
				),
				connectionPage([movieItem("m3", "Movie Three")], {
					hasNext: false,
					endCursor: "cursor-3",
				}),
			],
		});
		const user = userEvent.setup();
		renderRoute("/explore");

		// Titles render twice per card (poster fallback + caption); the
		// heading role pins the assertion to the caption.
		expect(
			await screen.findByRole("heading", { name: "Movie One" }),
		).toBeInTheDocument();
		expect(
			screen.getByRole("heading", { name: "Movie Two" }),
		).toBeInTheDocument();

		await user.click(screen.getByRole("button", { name: "Load more" }));

		// The second page is appended to the grid, not swapped in.
		expect(
			await screen.findByRole("heading", { name: "Movie Three" }),
		).toBeInTheDocument();
		expect(
			screen.getByRole("heading", { name: "Movie One" }),
		).toBeInTheDocument();

		const queries = mediaQueries(requests);
		expect(queries[queries.length - 1].get("after")).toBe("cursor-2");

		// Last page reached: the affordance disappears.
		expect(
			screen.queryByRole("button", { name: "Load more" }),
		).not.toBeInTheDocument();
	});

	it("renders the genre select from GET /v1/genres", async () => {
		serveExplore({ genres: ["Action", "Drama"] });
		renderRoute("/explore");

		const select = await screen.findByLabelText("Genre");
		const options = Array.from(select.querySelectorAll("option")).map(
			(o) => o.textContent,
		);
		expect(options).toEqual(["All genres", "Action", "Drama"]);
	});

	it("hides the genre select when the genre list is empty", async () => {
		const requests = recordRequests();
		serveExplore({ genres: [] });
		renderRoute("/explore");

		await waitFor(() =>
			expect(mediaQueries(requests).length).toBeGreaterThan(0),
		);
		expect(screen.queryByLabelText("Genre")).not.toBeInTheDocument();
	});

	it("filters by a language chosen by name, audio and subtitles apart", async () => {
		const requests = recordRequests();
		serveExplore();
		server.use(
			http.get(`${BASE_URL}/v1/languages`, () =>
				HttpResponse.json<components["schemas"]["MediaLanguages"]>({
					audio_languages: ["de", "ja"],
					subtitle_languages: ["en"],
				}),
			),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/explore");

		await user.selectOptions(
			await screen.findByLabelText("Audio language"),
			"Japanese",
		);
		await user.selectOptions(
			screen.getByLabelText("Subtitle language"),
			"English",
		);

		await waitFor(() =>
			expect(getLocation()).toBe(
				"/explore?audioLanguage=ja&subtitleLanguage=en",
			),
		);
		await waitFor(() =>
			expect(
				mediaQueries(requests).map((query) => [
					query.get("audio_language"),
					query.get("subtitle_language"),
				]),
			).toEqual([
				[null, null],
				["ja", null],
				["ja", "en"],
			]),
		);
		expect(requests.matching("GET", "/v1/languages")[0].query.toString()).toBe(
			"",
		);

		await user.click(screen.getByRole("button", { name: /Clear filters/ }));
		await waitFor(() => expect(getLocation()).toBe("/explore"));
	});

	it("shows a language a link asks for though no title has it any more", async () => {
		serveExplore();
		renderRoute("/explore?audioLanguage=JA&subtitleLanguage=not-one");

		expect(await screen.findByLabelText("Audio language")).toHaveValue("ja");
		expect(screen.queryByLabelText("Subtitle language")).toBeNull();
	});

	it("clears every filter but keeps the search text, in the URL", async () => {
		serveExplore({ genres: ["Action"] });
		const user = userEvent.setup();
		const { getLocation } = renderRoute(
			"/explore?q=matrix&mediaType=movie&genre=Action&yearFrom=1990&minRating=8&sortBy=rating&sortOrder=desc",
		);

		await user.click(
			await screen.findByRole("button", { name: /Clear filters/ }),
		);

		await waitFor(() => expect(getLocation()).toBe("/explore?q=matrix"));
	});

	it("hides the clear-filters affordance when no filter is active", async () => {
		const requests = recordRequests();
		serveExplore();
		renderRoute("/explore?q=matrix");

		await waitFor(() =>
			expect(mediaQueries(requests).length).toBeGreaterThan(0),
		);
		expect(
			screen.queryByRole("button", { name: /Clear filters/ }),
		).not.toBeInTheDocument();
	});

	it("writes the media-type toggle into the URL", async () => {
		serveExplore();
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/explore");

		await user.click(await screen.findByRole("button", { name: "Shows" }));

		await waitFor(() => expect(getLocation()).toBe("/explore?mediaType=show"));
	});

	it("tells an administrator alone how to fill an empty server", async () => {
		serveExplore();
		const { unmount } = renderRoute("/explore");
		expect(
			await screen.findByText("No media indexed yet."),
		).toBeInTheDocument();
		expect(document.body).not.toHaveTextContent(/scan|create/i);
		unmount();

		server.use(meAdminHandler);
		renderRoute("/explore");
		expect(
			await screen.findByText(/Create a library and scan it/),
		).toBeInTheDocument();
	});

	it("uses the first season that has a poster for show cards", async () => {
		serveExplore({
			mediaPages: [
				connectionPage(
					[
						showItem("s1", "Specials First", [
							{ poster_url: null },
							{ poster_url: "https://posters.test/season-1.jpg" },
						]),
					],
					{ hasNext: false },
				),
			],
		});
		renderRoute("/explore");

		const poster = await screen.findByAltText("Specials First");
		expect(poster).toHaveAttribute("src", "https://posters.test/season-1.jpg");
	});

	it("prefers the show's own poster to any season's", async () => {
		const withOwnPoster = showItem("s1", "Own Art", [
			{ poster_url: "https://posters.test/season-1.jpg" },
		]);
		if (withOwnPoster.media_type === "show") {
			withOwnPoster.poster_url = "https://posters.test/show.jpg";
		}
		serveExplore({
			mediaPages: [connectionPage([withOwnPoster], { hasNext: false })],
		});
		renderRoute("/explore");

		const poster = await screen.findByAltText("Own Art");
		expect(poster).toHaveAttribute("src", "https://posters.test/show.jpg");
	});

	it.each([
		["Title", "title", "asc"],
		["Date added", "date_added", "desc"],
		["Year", "year", "desc"],
		["Rating", "rating", "desc"],
		["Runtime", "runtime", "asc"],
	])(
		"sorts by %s in the direction that is most use first",
		async (label, field, order) => {
			const requests = recordRequests();
			// A search starts on its own sort, so that every one here is a change.
			renderRoute("/explore?q=matrix");
			await userEvent.selectOptions(
				await screen.findByRole("combobox", { name: "Sort by" }),
				label,
			);

			await waitFor(() => {
				const query = mediaQueries(requests).at(-1);
				expect(query?.get("sort_by")).toBe(field);
				expect(query?.get("sort_order")).toBe(order);
			});
			await userEvent.click(
				screen.getByRole("button", { name: /Sort direction/ }),
			);
			await waitFor(() =>
				expect(mediaQueries(requests).at(-1)?.get("sort_order")).toBe(
					order === "asc" ? "desc" : "asc",
				),
			);
		},
	);

	it("ranks a search by how well a title matches, and only a search", async () => {
		const requests = recordRequests();
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/explore");
		const sort = await screen.findByRole("combobox", { name: "Sort by" });
		expect(sort).toHaveDisplayValue("Title");
		expect(screen.queryByText("Best match")).not.toBeInTheDocument();

		const field = screen.getByRole("searchbox");
		await user.type(field, "matrix");
		await waitFor(() => expect(getLocation()).toBe("/explore?q=matrix"));
		expect(sort).toHaveDisplayValue("Best match");
		await waitFor(() => {
			const query = mediaQueries(requests).at(-1);
			expect(query?.get("query")).toBe("matrix");
			expect(query?.get("sort_by")).toBe("relevance");
			expect(query?.get("sort_order")).toBe("asc");
		});
		// One search for the word, none for the letters on the way to it.
		expect(mediaQueries(requests)).toHaveLength(2);

		// The server refuses to rank by relevance what nobody searched for.
		await user.clear(field);
		await waitFor(() => expect(getLocation()).toBe("/explore"));
		expect(sort).toHaveDisplayValue("Title");
		expect(
			mediaQueries(requests).filter(
				(q) => q.get("sort_by") === "relevance" && !q.has("query"),
			),
		).toEqual([]);
	});

	it("drops a relevance sort a link asks for", async () => {
		const requests = recordRequests();
		renderRoute("/explore?sortBy=relevance");
		await waitFor(() => expect(mediaQueries(requests)).toHaveLength(1));
		expect(mediaQueries(requests)[0].get("sort_by")).toBe("title");
	});

	it("shows in the search field what back and forward bring", async () => {
		const { history } = renderRoute("/explore?q=matrix");
		const field = await screen.findByRole("searchbox");
		expect(field).toHaveValue("matrix");
		act(() => history.push("/explore?q=alien"));
		await waitFor(() => expect(field).toHaveValue("alien"));
		act(() => history.back());
		await waitFor(() => expect(field).toHaveValue("matrix"));
	});

	it("keeps the titles on screen while the next search is under way", async () => {
		serveExplore({
			mediaPages: [
				connectionPage([movieItem("m1", "Movie One")], { hasNext: false }),
			],
		});
		renderRoute("/explore");
		await screen.findByRole("heading", { name: "Movie One" });

		let answer = () => {};
		const answered = new Promise<void>((resolve) => {
			answer = resolve;
		});
		server.use(
			http.get(`${BASE_URL}/v1/media`, async () => {
				await answered;
				return HttpResponse.json(
					connectionPage([movieItem("m2", "Movie Two")], { hasNext: false }),
				);
			}),
		);
		const { matching } = recordRequests();
		await userEvent.click(screen.getByRole("button", { name: "Movies" }));
		await waitFor(() => expect(matching("GET", "/v1/media")).toHaveLength(1));
		expect(screen.getByRole("heading", { name: "Movie One" })).toBeVisible();

		answer();
		await screen.findByRole("heading", { name: "Movie Two" });
		expect(
			screen.queryByRole("heading", { name: "Movie One" }),
		).not.toBeInTheDocument();
	});

	it("keeps what it loaded when the next page fails, and gets it on request", async () => {
		const requests = recordRequests();
		serveExplore({
			mediaPages: [
				connectionPage([movieItem("m1", "Movie One")], {
					hasNext: true,
					endCursor: "cursor-1",
				}),
			],
		});
		const user = userEvent.setup();
		renderRoute("/explore");
		await screen.findByRole("heading", { name: "Movie One" });

		server.use(http.get(`${BASE_URL}/v1/media`, () => problem(500, "no")));
		await user.click(screen.getByRole("button", { name: "Load more" }));
		await screen.findByRole("alert");
		expect(screen.getByRole("heading", { name: "Movie One" })).toBeVisible();

		serveExplore({
			mediaPages: [
				connectionPage([movieItem("m2", "Movie Two")], { hasNext: false }),
			],
		});
		await user.click(screen.getByRole("button", { name: "Try again" }));
		await screen.findByRole("heading", { name: "Movie Two" });
		expect(screen.getByRole("heading", { name: "Movie One" })).toBeVisible();
		expect(screen.queryByRole("alert")).not.toBeInTheDocument();
		expect(mediaQueries(requests).at(-1)?.get("after")).toBe("cursor-1");
	});

	it("offers a retry when nothing could be loaded, rather than none found", async () => {
		server.use(http.get(`${BASE_URL}/v1/media`, () => problem(500, "no")));
		renderRoute("/explore");
		await screen.findByRole("alert");
		expect(screen.queryByText("No media indexed yet.")).not.toBeInTheDocument();

		serveExplore({
			mediaPages: [
				connectionPage([movieItem("m1", "Movie One")], { hasNext: false }),
			],
		});
		await userEvent.click(screen.getByRole("button", { name: "Try again" }));
		await screen.findByRole("heading", { name: "Movie One" });
	});
});
