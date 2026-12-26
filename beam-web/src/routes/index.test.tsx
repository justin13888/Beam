import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import {
	BASE_URL,
	meAdminHandler,
	meUnauthenticatedHandler,
} from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

function movie(id: string, title: string): factory.MediaMetadata {
	return {
		media_type: "movie",
		...factory.movie({
			id,
			title: { original: title, localized: null, alternatives: [] },
		}),
	};
}

/** Answer each of the home page's two rows of titles by its sort. */
function serveTitles(bySort: Record<string, factory.MediaMetadata[]>) {
	server.use(
		http.get(`${BASE_URL}/v1/media`, ({ request }) => {
			const sort = new URL(request.url).searchParams.get("sort_by") ?? "";
			return HttpResponse.json(factory.connection(bySort[sort] ?? []));
		}),
	);
}

describe("/ (home)", () => {
	it("shows what was added last and what is rated best, best first", async () => {
		const requests = recordRequests();
		serveTitles({
			date_added: [movie("new", "Brand New")],
			rating: [movie("best", "Best Loved")],
		});
		renderRoute("/");

		const added = await screen.findByRole("region", { name: "Recently added" });
		expect(within(added).getByRole("link")).toHaveAttribute(
			"href",
			"/media/new",
		);
		const rated = await screen.findByRole("region", { name: "Top rated" });
		expect(within(rated).getByRole("link")).toHaveAttribute(
			"href",
			"/media/best",
		);

		const queries = requests.matching("GET", "/v1/media").map((r) => r.query);
		expect(queries.map((q) => q.get("sort_order"))).toEqual(["desc", "desc"]);
		// Unrated titles count as 0, and are not among the best.
		const topRated = queries.find((q) => q.get("sort_by") === "rating");
		expect(Number(topRated?.get("min_rating"))).toBeGreaterThan(0);
		const newest = queries.find((q) => q.get("sort_by") === "date_added");
		expect(newest?.has("min_rating")).toBe(false);
	});

	it("keeps the rows that loaded when one does not, and retries that one", async () => {
		let isDown = true;
		server.use(
			http.get(`${BASE_URL}/v1/media`, ({ request }) => {
				const isRated =
					new URL(request.url).searchParams.get("sort_by") === "rating";
				if (isRated && isDown) return problem(500, "no");
				return HttpResponse.json(
					factory.connection([
						isRated ? movie("best", "Best Loved") : movie("new", "Brand New"),
					]),
				);
			}),
		);
		renderRoute("/");

		const rated = await screen.findByRole("region", { name: "Top rated" });
		expect(within(rated).getByRole("alert")).toHaveTextContent(
			"Failed to load titles",
		);
		expect(
			await screen.findByRole("link", { name: /Brand New/ }),
		).toBeInTheDocument();

		isDown = false;
		await userEvent.click(
			within(rated).getByRole("button", { name: "Try again" }),
		);
		expect(
			await screen.findByRole("link", { name: /Best Loved/ }),
		).toBeInTheDocument();
	});

	it("lists each library with a link into its detail page", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				HttpResponse.json(
					factory.connection([
						factory.library({ id: "lib-1", name: "Movies", file_count: 1 }),
					]),
				),
			),
		);
		renderRoute("/");

		const link = await screen.findByRole("link", { name: /Movies/ });
		expect(link).toHaveAttribute("href", "/libraries/lib-1");
		expect(link).toHaveTextContent("1 file");
	});

	it("says the libraries failed to load rather than showing none", async () => {
		server.use(http.get(`${BASE_URL}/v1/libraries`, () => problem(500, "no")));
		renderRoute("/");

		expect(await screen.findByRole("alert")).toHaveTextContent(
			"Failed to load libraries",
		);
	});

	it("tells an administrator alone how to fill an empty server", async () => {
		const { unmount } = renderRoute("/");
		expect(await screen.findByText("Nothing here yet")).toBeInTheDocument();
		expect(screen.getByText("Browse Libraries")).toBeInTheDocument();
		expect(document.body).not.toHaveTextContent(/manage|scan|create/i);
		unmount();

		server.use(meAdminHandler);
		renderRoute("/");
		expect(
			await screen.findByText(/Create a library and scan it/),
		).toBeInTheDocument();
		expect(screen.getByText("Manage Libraries")).toBeInTheDocument();
	});

	it("asks for nothing on behalf of a signed-out visitor", async () => {
		const requests = recordRequests();
		server.use(meUnauthenticatedHandler);

		const { getLocation } = renderRoute("/");

		await waitFor(() => expect(getLocation()).toBe("/login?redirect=%2F"));
		expect(requests.all().map((r) => r.path)).toEqual(["/v1/me"]);
	});
});
