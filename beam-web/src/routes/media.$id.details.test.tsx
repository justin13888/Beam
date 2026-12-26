import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

const TITLE = { original: "Odd Taxi", localized: null, alternatives: [] };

/**
 * A server that remembers what is watched: marking a show marks its seasons,
 * and a season its episodes. Its lists follow, as the real one's do -- a
 * watched title leaves Continue Watching and is complete in the history.
 */
function serveShow() {
	const watched = new Set<string>();
	const episodeOf = (season: number, number: number) => {
		const id = `s${season}e${number}`;
		return factory.episode({
			id,
			episode_number: number,
			title: `Part ${number}`,
			file_id: `file-${id}`,
			duration_secs: 1440,
			thumbnail_url: `/v1/artwork/episode/${id}/thumbnail`,
			air_date: "2021-04-06",
			user_state: factory.userTitleState({ played: watched.has(id) }),
		});
	};
	const show = () =>
		factory.show({
			id: "show-1",
			title: TITLE,
			seasons: [
				factory.season({
					id: "season-0",
					season_number: 0,
					episodes: [episodeOf(0, 1)],
				}),
				factory.season({
					id: "season-1",
					season_number: 1,
					episodes: [episodeOf(1, 1), episodeOf(1, 2)],
				}),
				factory.season({
					id: "season-2",
					season_number: 2,
					episodes: [episodeOf(2, 1)],
				}),
			],
		});
	const mark =
		(isWatched: boolean) =>
		({ params }: { params: Record<string, unknown> }) => {
			const { seasons } = show();
			const marked = seasons
				.filter((s) => params.id === "show-1" || params.id === s.id)
				.flatMap((s) => s.episodes.map((e) => e.id));
			for (const id of marked.length > 0 ? marked : [String(params.id)]) {
				if (isWatched) watched.add(id);
				else watched.delete(id);
			}
			return new HttpResponse(null, { status: 204 });
		};
	server.use(
		http.get(`${BASE_URL}/v1/media/:id`, () =>
			HttpResponse.json({ media_type: "show", ...show() }),
		),
		http.put(`${BASE_URL}/v1/media/:id/watched`, mark(true)),
		http.delete(`${BASE_URL}/v1/media/:id/watched`, mark(false)),
		http.get(`${BASE_URL}/v1/continue-watching`, () =>
			HttpResponse.json(
				factory.connection(
					watched.has("s1e1")
						? []
						: [
								factory.continueWatchingItem({
									title: TITLE.original,
									media_id: "show-1",
									media_type: "show",
									episode_id: "s1e1",
								}),
							],
				),
			),
		),
	);
}

const details = () => screen.findByRole("list", { name: "Details" });

describe("/media/$id details", () => {
	it("shows what the server knows of a film", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/media/:id`, () =>
				HttpResponse.json({
					media_type: "movie",
					...factory.movie({
						title: {
							original: "千と千尋の神隠し",
							localized: "Spirited Away",
							alternatives: [],
						},
						year: 2001,
						runtime_mins: 125,
						content_rating: "PG",
						genres: ["Animation", "Fantasy"],
						ratings: { tmdb: 8.54 },
						poster_url: "/v1/artwork/movie/m/poster",
						backdrop_url: "/v1/artwork/movie/m/backdrop",
					}),
				}),
			),
		);
		const { container } = renderRoute("/media/movie-1");

		await screen.findByRole("heading", { level: 1, name: "Spirited Away" });
		expect(document.title).toBe("Spirited Away · Beam");
		expect(screen.getByText("千と千尋の神隠し")).toBeInTheDocument();
		expect(
			within(await details())
				.getAllByRole("listitem")
				.map((item) => item.textContent),
		).toEqual(["2001", "2h 5m", "PG", "Rated8.5out of 10"]);
		expect(
			within(screen.getByRole("list", { name: "Genres" }))
				.getAllByRole("listitem")
				.map((item) => item.textContent),
		).toEqual(["Animation", "Fantasy"]);
		expect(screen.getByAltText("Spirited Away")).toHaveAttribute(
			"src",
			`${BASE_URL}/v1/artwork/movie/m/poster`,
		);
		expect(
			container.querySelector(
				`img[src="${BASE_URL}/v1/artwork/movie/m/backdrop"]`,
			),
		).toBeInTheDocument();
	});

	it("says a title is not there, with a way on", async () => {
		renderRoute("/media/gone");
		await screen.findByRole("heading", { name: "Media not found" });
		expect(document.title).toBe("Media not found · Beam");
		expect(
			screen.getByRole("link", { name: "Explore titles" }),
		).toHaveAttribute("href", "/explore");
	});
});

describe("/media/$id episodes", () => {
	it("shows one season at a time, each episode with its picture and length", async () => {
		serveShow();
		renderRoute("/media/show-1");

		const picker = await screen.findByRole("combobox", { name: "Season" });
		// Specials are listed first and wait to be asked for.
		expect(picker).toHaveDisplayValue("Season 1");
		expect(
			within(picker)
				.getAllByRole("option")
				.map((option) => option.textContent),
		).toEqual(["Specials", "Season 1", "Season 2"]);
		const row = screen.getByRole("button", { name: /Part 2/ });
		expect(row).toHaveTextContent("24m");
		expect(row).toHaveTextContent(/Apr.*2021|2021.*Apr/);
		expect(row.querySelector("img")).toHaveAttribute(
			"src",
			`${BASE_URL}/v1/artwork/episode/s1e2/thumbnail`,
		);

		await userEvent.selectOptions(picker, "Season 2");
		expect(screen.getByRole("button", { name: /Part 1/ })).toBeInTheDocument();
		expect(
			screen.queryByRole("button", { name: /Part 2/ }),
		).not.toBeInTheDocument();
	});

	it("opens on the season of the episode a link names", async () => {
		serveShow();
		renderRoute("/media/show-1?episodeId=s2e1");
		expect(
			await screen.findByRole("combobox", { name: "Season" }),
		).toHaveDisplayValue("Season 2");
		expect(screen.getByRole("button", { name: /Part 1/ })).toHaveAttribute(
			"aria-current",
			"true",
		);
	});

	it("opens on the first season not finished", async () => {
		serveShow();
		await fetch(`${BASE_URL}/v1/media/season-1/watched`, { method: "PUT" });
		renderRoute("/media/show-1");
		expect(
			await screen.findByRole("combobox", { name: "Season" }),
		).toHaveDisplayValue("Season 2");
	});

	it("keeps the picked episode in the address, so a reload returns to it", async () => {
		serveShow();
		const { getLocation } = renderRoute("/media/show-1?episodeId=s1e1");
		await userEvent.click(
			await screen.findByRole("button", { name: /Part 2/ }),
		);
		await waitFor(() =>
			expect(getLocation()).toBe("/media/show-1?episodeId=s1e2"),
		);
	});
});

describe("marking a title watched", () => {
	it("marks an episode, its season and its show, and takes each back", async () => {
		const requests = recordRequests();
		serveShow();
		const user = userEvent.setup();
		renderRoute("/media/show-1");
		const press = async (name: string) =>
			user.click(await screen.findByRole("button", { name }));
		const marks = () =>
			requests
				.all()
				.filter((r) => r.path.endsWith("/watched"))
				.map((r) => `${r.method} ${r.path}`);

		await press("Mark episode 1 watched");
		await screen.findByRole("button", { name: "Mark episode 1 unwatched" });
		expect(screen.getByText("1 of 2 watched")).toBeInTheDocument();
		expect(await details()).toHaveTextContent("1 of 4 watched");

		await press("Mark season watched");
		await screen.findByRole("button", { name: "Mark season unwatched" });
		expect(
			screen.getByRole("button", { name: "Mark episode 2 unwatched" }),
		).toBeInTheDocument();

		await press("Mark show watched");
		await screen.findByRole("button", { name: "Mark show unwatched" });
		expect(within(await details()).getByText("Watched")).toBeInTheDocument();

		await press("Mark show unwatched");
		await screen.findByRole("button", { name: "Mark show watched" });
		expect(await details()).not.toHaveTextContent("atched");

		expect(marks()).toEqual([
			"PUT /v1/media/s1e1/watched",
			"PUT /v1/media/season-1/watched",
			"PUT /v1/media/show-1/watched",
			"DELETE /v1/media/show-1/watched",
		]);
	});

	it("is what home says too, without a reload", async () => {
		const requests = recordRequests();
		serveShow();
		const { history } = renderRoute("/");
		const user = userEvent.setup();
		await user.click(await screen.findByRole("link", { name: /Odd Taxi/ }));
		await user.click(
			await screen.findByRole("button", { name: "Mark episode 1 watched" }),
		);
		await screen.findByRole("button", { name: "Mark episode 1 unwatched" });

		// Read again as the mark is made, so home never opens on the old row.
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/continue-watching")).toHaveLength(2),
		);
		history.push("/");
		expect(await screen.findByText("Nothing here yet")).toBeInTheDocument();
		expect(
			screen.queryByRole("link", { name: /Odd Taxi/ }),
		).not.toBeInTheDocument();
	});

	it("has the history read again too", async () => {
		const requests = recordRequests();
		serveShow();
		const { history } = renderRoute("/history");
		await screen.findByText(/Nothing watched yet/);
		history.push("/media/show-1");
		await userEvent.click(
			await screen.findByRole("button", { name: "Mark episode 1 watched" }),
		);

		// As the mark is made, not once the viewer goes back to it.
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/history")).toHaveLength(2),
		);
	});

	it("says why it could not, and leaves the mark as it was", async () => {
		serveShow();
		server.use(
			http.put(`${BASE_URL}/v1/media/:id/watched`, () =>
				problem(404, "No title has that id", "#media-not-found"),
			),
		);
		renderRoute("/media/show-1");
		await userEvent.click(
			await screen.findByRole("button", { name: "Mark show watched" }),
		);
		expect(await screen.findByText("No title has that id")).toBeInTheDocument();
		await waitFor(() =>
			expect(
				screen.getByRole("button", { name: "Mark show watched" }),
			).toBeEnabled(),
		);
	});
});
