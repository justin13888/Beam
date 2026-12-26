import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import { BASE_URL, meUnauthenticatedHandler } from "@/test/handlers";
import { renderRoute, waitForRouter } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

const movieInProgress = factory.historyItem({
	file_id: "file-1",
	media_id: "movie-1",
	title: "Inception",
	last_played_at: new Date(Date.now() - 5 * 60_000).toISOString(),
});

const movieCompleted = factory.historyItem({
	file_id: "file-2",
	media_id: "movie-2",
	position_secs: 5900,
	played: true,
	last_played_at: new Date(Date.now() - 3 * 3600_000).toISOString(),
});

const showEpisode = factory.historyItem({
	file_id: "file-3",
	media_id: "show-1",
	media_type: "show",
	title: "Severance",
	season_number: 1,
	episode_number: 2,
	episode_title: "Half Loop",
	episode_id: "ep-1",
	position_secs: 300,
	duration_secs: 1500,
	last_played_at: new Date(Date.now() - 2 * 86400_000).toISOString(),
});

/**
 * Serve `/v1/history`. When `total` exceeds the page, the page reports a next
 * one after the cursor `cursor-1`.
 */
function serveHistory(
	items: components["schemas"]["HistoryItem"][],
	total: number,
) {
	const more = total > items.length;
	server.use(
		http.get(`${BASE_URL}/v1/history`, () =>
			HttpResponse.json<components["schemas"]["HistoryConnection"]>(
				factory.countedConnection(
					items,
					{ has_next_page: more, end_cursor: more ? "cursor-1" : null },
					total,
				),
			),
		),
	);
}

describe("/history", () => {
	it("redirects to login when the session is not authenticated", async () => {
		server.use(meUnauthenticatedHandler);

		const { getLocation } = renderRoute("/history");
		await waitForRouter();

		await waitFor(() =>
			expect(getLocation()).toBe("/login?redirect=%2Fhistory"),
		);
	});

	it("renders a row per history item with title, completed badge and episode tag", async () => {
		serveHistory([movieInProgress, movieCompleted, showEpisode], 3);
		renderRoute("/history");

		expect(await screen.findByText("Inception")).toBeInTheDocument();
		expect(screen.getByText("Arrival")).toBeInTheDocument();
		expect(screen.getByText("Severance")).toBeInTheDocument();
		expect(screen.getAllByText("Completed")).toHaveLength(1);
		expect(screen.getByText("S1 E2 · Half Loop")).toBeInTheDocument();
		expect(screen.getByText("Watched 5m ago")).toBeInTheDocument();
		expect(screen.getByText("Watched 3h ago")).toBeInTheDocument();
	});

	it("draws every row from the list itself, with no request per title", async () => {
		const requests = recordRequests();
		serveHistory([movieInProgress, showEpisode], 2);
		renderRoute("/history");

		await screen.findByText("Severance");
		expect(requests.all().map((r) => r.path)).toEqual([
			"/v1/me",
			"/v1/history",
		]);
	});

	it("adds the next page to the rows, which a failed one leaves in place", async () => {
		const requests = recordRequests();
		serveHistory([movieInProgress], 120);
		const user = userEvent.setup();
		renderRoute("/history");

		await screen.findByText("Inception");
		const [first] = requests.matching("GET", "/v1/history");
		expect(first.query.get("first")).toBe("50");
		expect(first.query.has("after")).toBe(false);

		server.use(http.get(`${BASE_URL}/v1/history`, () => problem(500, "no")));
		await user.click(screen.getByRole("button", { name: "Load more" }));
		expect(await screen.findByRole("alert")).toHaveTextContent(
			"Failed to load watch history",
		);
		expect(screen.getByText("Inception")).toBeInTheDocument();

		serveHistory([movieCompleted], 1);
		await user.click(screen.getByRole("button", { name: "Try again" }));
		expect(await screen.findByText("Arrival")).toBeInTheDocument();
		expect(screen.getByText("Inception")).toBeInTheDocument();
		expect(
			requests.matching("GET", "/v1/history").at(-1)?.query.get("after"),
		).toBe("cursor-1");
		expect(
			screen.queryByRole("button", { name: "Load more" }),
		).not.toBeInTheDocument();
	});

	it("offers a retry when the list cannot be read", async () => {
		server.use(http.get(`${BASE_URL}/v1/history`, () => problem(500, "no")));
		renderRoute("/history");
		await screen.findByRole("alert");
		expect(screen.queryByText(/Nothing watched yet/)).not.toBeInTheDocument();

		serveHistory([movieInProgress], 1);
		await userEvent.click(screen.getByRole("button", { name: "Try again" }));
		expect(await screen.findByText("Inception")).toBeInTheDocument();
	});

	it("links Resume to the media page with the file deep-link", async () => {
		serveHistory([movieInProgress], 1);
		renderRoute("/history");

		const resume = await screen.findByRole("link", { name: /resume/i });
		expect(resume).toHaveAttribute("href", "/media/movie-1?fileId=file-1");
	});

	it("links an episode's Resume and Start over to the episode", async () => {
		serveHistory([showEpisode], 1);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/history");

		const href = "/media/show-1?fileId=file-3&episodeId=ep-1";
		expect(
			await screen.findByRole("link", { name: /resume/i }),
		).toHaveAttribute("href", href);
		await user.click(screen.getByRole("button", { name: /start over/i }));
		await waitFor(() => expect(getLocation()).toBe(href));
	});

	it("Start over zeroes progress for the right file then navigates to it", async () => {
		const requests = recordRequests();
		serveHistory([movieInProgress], 1);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/history");

		await user.click(
			await screen.findByRole("button", { name: /start over/i }),
		);

		await waitFor(() => {
			const puts = requests.matching("PUT", "/v1/files/file-1/progress");
			expect(puts).toHaveLength(1);
			expect(puts[0].body).toEqual({ position_secs: 0, duration_secs: 6000 });
		});
		await waitFor(() =>
			expect(getLocation()).toBe("/media/movie-1?fileId=file-1"),
		);
	});

	it("shows an empty state when nothing has been watched", async () => {
		serveHistory([], 0);
		renderRoute("/history");

		expect(await screen.findByText(/Nothing watched yet/)).toBeInTheDocument();
	});
});
