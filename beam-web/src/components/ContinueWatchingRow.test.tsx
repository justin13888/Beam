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

/** Exercised through the home page that mounts it. */
function serveContinueWatching(
	items: ReturnType<typeof factory.continueWatchingItem>[],
) {
	server.use(
		http.get(`${BASE_URL}/v1/continue-watching`, () =>
			HttpResponse.json(factory.connection(items)),
		),
	);
}

const nextUp = factory.continueWatchingItem({
	reason: "next_up",
	file_id: "file-3",
	media_id: "show-3",
	media_type: "show",
	title: "Severance",
	episode_id: "ep-3",
	season_number: 2,
	episode_number: 4,
	episode_title: "Woe's Hollow",
	position_secs: 0,
	poster_url: "/v1/artwork/show/show-3/poster",
	thumbnail_url: "/v1/artwork/episode/ep-3/thumbnail",
});

describe("ContinueWatchingRow", () => {
	it("renders nothing when there is nothing in progress", async () => {
		renderRoute("/");

		expect(await screen.findByText("Nothing here yet")).toBeInTheDocument();
		expect(screen.queryByText("Continue Watching")).not.toBeInTheDocument();
	});

	it("links a card straight back to the exact file that was playing, and says how much is left", async () => {
		serveContinueWatching([
			factory.continueWatchingItem({
				title: "Primer",
				file_id: "file-9",
				media_id: "movie-9",
				position_secs: 300,
				duration_secs: 1200,
			}),
		]);
		renderRoute("/");

		const link = await screen.findByRole("link", { name: /Primer/ });
		expect(link).toHaveAttribute("href", "/media/movie-9?fileId=file-9");
		expect(link).toHaveTextContent("15m left");
		expect(link).not.toHaveTextContent("Next episode");
	});

	it("names the episode that will play, and that it is the next one", async () => {
		serveContinueWatching([nextUp]);
		renderRoute("/");

		const link = await screen.findByRole("link", { name: /Severance/ });
		expect(link).toHaveAttribute(
			"href",
			"/media/show-3?fileId=file-3&episodeId=ep-3",
		);
		expect(link).toHaveTextContent("S2 E4 · Woe's Hollow");
		expect(link).toHaveTextContent("Next episode");
		expect(link).not.toHaveTextContent("left");
	});

	it("shows the episode's own picture, else the title's", async () => {
		serveContinueWatching([
			nextUp,
			factory.continueWatchingItem({
				title: "Primer",
				file_id: "file-9",
				poster_url: "/v1/artwork/movie/movie-9/poster",
			}),
		]);
		renderRoute("/");

		const art = async (name: RegExp) =>
			within(await screen.findByRole("link", { name }))
				.getByRole("presentation")
				.getAttribute("src");
		expect(await art(/Severance/)).toBe(
			`${BASE_URL}/v1/artwork/episode/ep-3/thumbnail`,
		);
		expect(await art(/Primer/)).toBe(
			`${BASE_URL}/v1/artwork/movie/movie-9/poster`,
		);
	});

	it("draws every card from the row itself, with no request per title", async () => {
		const requests = recordRequests();
		serveContinueWatching([nextUp, factory.continueWatchingItem()]);
		renderRoute("/");

		await screen.findByRole("link", { name: /Arrival/ });
		expect(
			requests.all().filter((r) => r.path.startsWith("/v1/media/")),
		).toEqual([]);
	});

	it("says it failed to load, and recovers on request", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/continue-watching`, () =>
				problem(500, "database exploded"),
			),
		);
		renderRoute("/");

		const row = await screen.findByRole("region", {
			name: "Continue Watching",
		});
		expect(within(row).getByRole("alert")).toHaveTextContent(
			"Failed to load continue watching",
		);

		serveContinueWatching([nextUp]);
		await userEvent.click(
			within(row).getByRole("button", { name: "Try again" }),
		);
		expect(
			await screen.findByRole("link", { name: /Severance/ }),
		).toBeInTheDocument();
		await waitFor(() =>
			expect(screen.queryByRole("alert")).not.toBeInTheDocument(),
		);
	});
});
