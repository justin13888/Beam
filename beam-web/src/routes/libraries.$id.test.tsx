import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import { BASE_URL, meAdminHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

type LibraryFile = components["schemas"]["LibraryFile"];

const testLibrary = factory.library({
	id: "lib-1",
	name: "Movies",
	file_count: 3,
});

function libraryFile(overrides: Partial<LibraryFile> = {}): LibraryFile {
	return {
		id: "file-x",
		library_id: "lib-1",
		path: "/media/movies/Untitled.mkv",
		hash: "0",
		size_bytes: 1024,
		status: "known",
		content_type: "movie",
		mime_type: "video/x-matroska",
		container_format: "mkv",
		scanned_at: "2024-01-01T00:00:00Z",
		updated_at: "2024-01-01T00:00:00Z",
		...overrides,
	};
}

const files: LibraryFile[] = [
	libraryFile({
		id: "f-a",
		path: "/media/movies/Alpha.mkv",
		size_bytes: 1024,
		status: "known",
		content_type: "movie",
		updated_at: "2024-01-01T00:00:00Z",
	}),
	libraryFile({
		id: "f-b",
		path: "/media/movies/Beta.mp4",
		size_bytes: 2048,
		status: "changed",
		content_type: "episode",
		updated_at: "2024-02-01T00:00:00Z",
	}),
	libraryFile({
		id: "f-c",
		path: "/media/movies/Gamma.avi",
		size_bytes: 512,
		status: "unknown",
		content_type: "unclassified",
		updated_at: "2024-03-01T00:00:00Z",
	}),
];

/** Serve the library and its files; `filesStatus` drives the failure branch. */
function serveLibrary({ filesStatus = 200 }: { filesStatus?: number } = {}) {
	server.use(
		http.get(`${BASE_URL}/v1/libraries/:id`, () =>
			HttpResponse.json(testLibrary),
		),
		http.get(`${BASE_URL}/v1/libraries/:id/files`, () =>
			filesStatus === 200
				? HttpResponse.json(factory.connection(files))
				: problem(filesStatus, "boom", "#internal"),
		),
	);
}

function renderPage() {
	return renderRoute("/libraries/lib-1");
}

/** The rendered file rows' filenames, in DOM (i.e. sorted) order. */
function filenameOrder(): string[] {
	return screen
		.getAllByText(/\.(mkv|mp4|avi)$/)
		.map((el) => el.textContent ?? "");
}

describe("/libraries/$id for a viewer who is not an administrator", () => {
	it("shows the titles and files with no word of scanning", async () => {
		const requests = recordRequests();
		serveLibrary();
		server.use(
			http.get(`${BASE_URL}/v1/libraries/:id`, () =>
				HttpResponse.json({
					...testLibrary,
					last_scan_finished_at: "2026-01-01T00:00:00Z",
				}),
			),
		);
		renderPage();

		expect(await screen.findByText("Alpha.mkv")).toBeInTheDocument();
		await screen.findByText(/No titles in this library yet/);
		expect(document.body).not.toHaveTextContent(/manage|scan/i);
		expect(
			requests.all().filter(({ path }) => path.startsWith("/v1/admin")),
		).toEqual([]);
	});

	it("does not tell them to scan an empty library", async () => {
		serveLibrary();
		server.use(
			http.get(`${BASE_URL}/v1/libraries/:id/files`, () =>
				HttpResponse.json(factory.connection([])),
			),
		);
		renderPage();

		expect(await screen.findByText("No files indexed")).toBeInTheDocument();
		expect(document.body).not.toHaveTextContent(/scan/i);
	});
});

describe("/libraries/$id", () => {
	stubEventSource();
	beforeEach(() => server.use(meAdminHandler));

	it("follows a scan live and reads the files again when it ends", async () => {
		const requests = recordRequests();
		const job = factory.scanJob({ id: "job-1", library_id: "lib-1" });
		serveLibrary();
		renderPage();
		await screen.findByText("Alpha.mkv");
		const stream = FakeEventSource.current();
		await screen.findByText("Not scanned");

		stream.send(
			factory.scanEvent(job, "progress", {
				total_count: 4,
				processed_count: 1,
			}),
		);
		expect(
			await screen.findByText("Scanning 1 of 4 files"),
		).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Scanning..." })).toBeDisabled();

		// Another library's scan is not this one's.
		stream.send(
			factory.scanEvent({ id: "job-2", library_id: "lib-2" }, "progress", {
				total_count: 9,
				processed_count: 9,
			}),
		);
		expect(screen.getByText("Scanning 1 of 4 files")).toBeInTheDocument();

		const reads = requests.matching("GET", "/v1/libraries/lib-1/files").length;
		server.use(
			http.get(`${BASE_URL}/v1/admin/libraries/:id/scan`, () =>
				HttpResponse.json({ ...job, state: "succeeded" }),
			),
		);
		stream.send(factory.scanEvent(job, "completed"));
		expect(
			await screen.findByRole("button", { name: "Scan Library" }),
		).toBeEnabled();
		await waitFor(() =>
			expect(
				requests.matching("GET", "/v1/libraries/lib-1/files").length,
			).toBeGreaterThan(reads),
		);
	});

	it("lists the files a scan has queued as soon as it reports them", async () => {
		const requests = recordRequests();
		const job = factory.scanJob({ id: "job-1", library_id: "lib-1" });
		serveLibrary();
		const user = userEvent.setup();
		renderPage();
		await screen.findByText("Alpha.mkv");
		await screen.findByText("Not scanned");
		server.use(
			http.get(`${BASE_URL}/v1/libraries/:id/files`, () =>
				HttpResponse.json(
					factory.connection([
						...files,
						libraryFile({
							id: "f-d",
							path: "Delta.mkv",
							status: "queued",
							content_type: "unclassified",
							mime_type: null,
							container_format: null,
						}),
					]),
				),
			),
		);

		const stream = FakeEventSource.current();
		stream.send(factory.scanEvent(job, "started"));
		await screen.findByRole("button", { name: "Scanning..." });
		expect(screen.queryByText("Delta.mkv")).not.toBeInTheDocument();
		stream.send(factory.scanEvent(job, "progress", { total_count: 4 }));

		expect(await screen.findByText("Delta.mkv")).toBeInTheDocument();
		const reads = requests.matching("GET", "/v1/libraries/lib-1/files").length;

		// The next report comes while the list is fresh, and reads nothing.
		stream.send(
			factory.scanEvent(job, "progress", {
				total_count: 4,
				processed_count: 1,
			}),
		);
		await screen.findByText("Scanning 1 of 4 files");
		expect(requests.matching("GET", "/v1/libraries/lib-1/files")).toHaveLength(
			reads,
		);

		await user.click(screen.getByRole("button", { name: "Queued" }));
		await waitFor(() => expect(filenameOrder()).toEqual(["Delta.mkv"]));
		expect(
			screen.getByText("Queued", { selector: "span" }),
		).toBeInTheDocument();
	});

	it("reads the files again as a scan goes on, once the list is no longer fresh", async () => {
		const requests = recordRequests();
		const job = factory.scanJob({ id: "job-1", library_id: "lib-1" });
		serveLibrary();
		renderPage();
		await screen.findByText("Alpha.mkv");
		await screen.findByText("Not scanned");
		const reads = () =>
			requests.matching("GET", "/v1/libraries/lib-1/files").length;
		const stream = FakeEventSource.current();
		stream.send(factory.scanEvent(job, "progress", { total_count: 4 }));
		await waitFor(() => expect(reads()).toBe(2));
		await screen.findByText("Scanning 0 of 4 files");

		const now = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 5_000);
		try {
			stream.send(
				factory.scanEvent(job, "progress", {
					total_count: 4,
					processed_count: 1,
				}),
			);
			await waitFor(() => expect(reads()).toBe(3));
		} finally {
			now.mockRestore();
		}
	});

	it("renders the library name and a row per file with size and status", async () => {
		serveLibrary();
		renderPage();

		expect(
			await screen.findByRole("heading", { name: "Movies" }),
		).toBeInTheDocument();
		expect(screen.getByText("Alpha.mkv")).toBeInTheDocument();
		expect(screen.getByText("Beta.mp4")).toBeInTheDocument();
		expect(screen.getByText("Gamma.avi")).toBeInTheDocument();
		// Human-readable size and the status badge label (a <span>, distinct
		// from the same-named "Indexed" status-filter button).
		expect(screen.getByText("1 KB")).toBeInTheDocument();
		expect(
			screen.getByText("Indexed", { selector: "span" }),
		).toBeInTheDocument();
		// Footer row count.
		expect(screen.getByText(/Showing 3 of 3 files/)).toBeInTheDocument();
	});

	it("walks every page of the file connection", async () => {
		const requests = recordRequests();
		const [first, second, third] = files;
		server.use(
			http.get(`${BASE_URL}/v1/libraries/:id`, () =>
				HttpResponse.json(testLibrary),
			),
			http.get(`${BASE_URL}/v1/libraries/:id/files`, ({ request }) =>
				new URL(request.url).searchParams.get("after") === "page-2"
					? HttpResponse.json(factory.connection([third]))
					: HttpResponse.json(
							factory.connection([first, second], {
								has_next_page: true,
								end_cursor: "page-2",
							}),
						),
			),
		);
		renderPage();

		// All three rows, though no single response carried them all.
		expect(await screen.findByText("Gamma.avi")).toBeInTheDocument();
		expect(screen.getByText("Alpha.mkv")).toBeInTheDocument();
		expect(screen.getByText(/Showing 3 of 3 files/)).toBeInTheDocument();

		const sent = requests.matching("GET", "/v1/libraries/lib-1/files");
		expect(sent.map((r) => r.query.get("after"))).toEqual([null, "page-2"]);
		expect(sent.every((r) => r.query.get("first") === "500")).toBe(true);
	});

	it("narrows the table with the client-side search filter", async () => {
		serveLibrary();
		const user = userEvent.setup();
		renderPage();

		await screen.findByText("Alpha.mkv");
		await user.type(screen.getByPlaceholderText(/Search files/), "Beta");

		await waitFor(() =>
			expect(screen.queryByText("Alpha.mkv")).not.toBeInTheDocument(),
		);
		expect(screen.getByText("Beta.mp4")).toBeInTheDocument();
		expect(screen.queryByText("Gamma.avi")).not.toBeInTheDocument();
	});

	it("filters by index status", async () => {
		serveLibrary();
		const user = userEvent.setup();
		renderPage();

		await screen.findByText("Alpha.mkv");
		await user.click(screen.getByRole("button", { name: "Changed" }));

		await waitFor(() =>
			expect(screen.queryByText("Alpha.mkv")).not.toBeInTheDocument(),
		);
		// Beta is the only "Changed" file.
		expect(screen.getByText("Beta.mp4")).toBeInTheDocument();
		expect(screen.queryByText("Gamma.avi")).not.toBeInTheDocument();
	});

	it("sorts by size and toggles direction on repeated header clicks", async () => {
		serveLibrary();
		const user = userEvent.setup();
		renderPage();

		await screen.findByText("Alpha.mkv");
		// Default sort is path ascending.
		expect(filenameOrder()).toEqual(["Alpha.mkv", "Beta.mp4", "Gamma.avi"]);

		// Size ascending: 512 (Gamma) < 1024 (Alpha) < 2048 (Beta).
		await user.click(screen.getByRole("button", { name: "Size" }));
		await waitFor(() =>
			expect(filenameOrder()).toEqual(["Gamma.avi", "Alpha.mkv", "Beta.mp4"]),
		);

		// Second click flips to descending.
		await user.click(screen.getByRole("button", { name: "Size" }));
		await waitFor(() =>
			expect(filenameOrder()).toEqual(["Beta.mp4", "Alpha.mkv", "Gamma.avi"]),
		);
	});

	it("browses this library's titles alone, with the filters in the URL", async () => {
		const requests = recordRequests();
		serveLibrary();
		server.use(
			http.get(`${BASE_URL}/v1/media`, () =>
				HttpResponse.json(
					factory.connection([
						{
							media_type: "movie",
							...factory.movie({
								id: "m1",
								title: { original: "Alpha", localized: null, alternatives: [] },
							}),
						},
					]),
				),
			),
		);
		const user = userEvent.setup();
		const { getLocation } = renderRoute("/libraries/lib-1?minRating=8");

		expect(
			await screen.findByRole("heading", { name: "Alpha" }),
		).toBeInTheDocument();
		// The management view is still there beside it.
		expect(await screen.findByText("Alpha.mkv")).toBeInTheDocument();
		expect(
			screen.getByRole("button", { name: "Scan Library" }),
		).toBeInTheDocument();

		await user.click(screen.getByRole("button", { name: "Movies" }));
		await waitFor(() =>
			expect(getLocation()).toBe(
				"/libraries/lib-1?minRating=8&mediaType=movie",
			),
		);
		await waitFor(() =>
			expect(
				requests
					.matching("GET", "/v1/media")
					.map((r) => [
						r.query.get("library_id"),
						r.query.get("min_rating"),
						r.query.get("media_type"),
					]),
			).toEqual([
				["lib-1", "8", null],
				["lib-1", "8", "movie"],
			]),
		);
	});

	it("offers the languages of this library's titles alone", async () => {
		const requests = recordRequests();
		serveLibrary();
		server.use(
			http.get(`${BASE_URL}/v1/languages`, () =>
				HttpResponse.json({
					audio_languages: ["ja"],
					subtitle_languages: [],
				}),
			),
		);
		renderRoute("/libraries/lib-1");

		expect(await screen.findByLabelText("Audio language")).toBeInTheDocument();
		expect(
			requests
				.matching("GET", "/v1/languages")
				.map((r) => r.query.get("library_id")),
		).toEqual(["lib-1"]);
	});

	it("still browses the titles when the file list fails to load", async () => {
		const requests = recordRequests();
		serveLibrary({ filesStatus: 500 });
		renderPage();

		expect(
			await screen.findByText(/No titles in this library yet/),
		).toBeInTheDocument();
		expect(
			requests
				.matching("GET", "/v1/media")
				.every((r) => r.query.get("library_id") === "lib-1"),
		).toBe(true);
	});

	it("shows an error state with a retry affordance when files fail to load", async () => {
		serveLibrary({ filesStatus: 500 });
		renderPage();

		expect(
			await screen.findByText(/Error: Failed to load library files/),
		).toBeInTheDocument();
		expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
	});

	it("says a scan is already running, and clears that when the next one starts", async () => {
		serveLibrary();
		server.use(
			http.post(
				`${BASE_URL}/v1/admin/libraries/:id/scan`,
				() =>
					problem(
						409,
						"A scan of this library is already queued or running",
						"#library-scan-in-progress",
					),
				{ once: true },
			),
		);
		const requests = recordRequests();
		const user = userEvent.setup();
		renderPage();
		await screen.findByText("Alpha.mkv");

		const reads = () => ({
			library: requests.matching("GET", "/v1/libraries/lib-1").length,
			files: requests.matching("GET", "/v1/libraries/lib-1/files").length,
		});
		const before = reads();
		await user.click(screen.getByRole("button", { name: "Scan Library" }));
		expect(
			await screen.findByText("This library is already being scanned."),
		).toBeInTheDocument();
		expect(screen.queryByText(/Scan failed/)).not.toBeInTheDocument();
		// Both are read again, so the page can show what the running scan finds.
		await waitFor(() => {
			expect(reads().library).toBeGreaterThan(before.library);
			expect(reads().files).toBeGreaterThan(before.files);
		});

		// The handler above answered once; this scan is accepted.
		await user.click(
			await screen.findByRole("button", { name: "Scan Library" }),
		);
		await waitFor(() =>
			expect(
				requests.matching("POST", "/v1/admin/libraries/lib-1/scan"),
			).toHaveLength(2),
		);
		await waitFor(() =>
			expect(
				screen.queryByText("This library is already being scanned."),
			).not.toBeInTheDocument(),
		);
	});

	it("shows any other refused scan as a failure", async () => {
		serveLibrary();
		server.use(
			http.post(`${BASE_URL}/v1/admin/libraries/:id/scan`, () =>
				problem(404, "No such library", "#library-not-found"),
			),
		);
		const user = userEvent.setup();
		renderPage();
		await screen.findByText("Alpha.mkv");

		await user.click(screen.getByRole("button", { name: "Scan Library" }));

		expect(
			await screen.findByText("Could not start a scan: No such library"),
		).toBeInTheDocument();
		expect(
			screen.queryByText("This library is already being scanned."),
		).not.toBeInTheDocument();
	});
});
