import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { HttpResponse, http } from "msw";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import { BASE_URL, meAdminHandler } from "@/test/handlers";
import { renderRoute } from "@/test/harness";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";

const testLibrary = factory.library({
	id: "lib-1",
	name: "Movies",
	file_count: 3,
});

function serveLibraries(...extra: Parameters<typeof server.use>) {
	server.use(
		...extra,
		http.get(`${BASE_URL}/v1/libraries`, () =>
			HttpResponse.json(factory.connection([testLibrary])),
		),
	);
}

describe("/libraries for a viewer who is not an administrator", () => {
	it("offers and mentions no management, and asks for nothing of it", async () => {
		const requests = recordRequests();
		// A scan is under way, and still none of this viewer's business.
		server.use(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				HttpResponse.json(
					factory.connection([
						{
							...testLibrary,
							last_scan_started_at: "2026-01-02T00:00:00Z",
							last_scan_finished_at: "2026-01-01T00:00:00Z",
							last_scan_file_count: 3,
						},
					]),
				),
			),
		);
		renderRoute("/libraries");

		await screen.findByText("Movies");
		expect(
			screen.getByRole("button", { name: /View Files/ }),
		).toBeInTheDocument();
		expect(
			screen.queryByRole("button", { name: /Add|Create|Scan|Delete/ }),
		).not.toBeInTheDocument();
		expect(document.body).not.toHaveTextContent(/manage|scan/i);
		expect(
			requests.all().filter(({ path }) => path.startsWith("/v1/admin")),
		).toEqual([]);
	});

	it("does not invite them to create the first library", async () => {
		renderRoute("/libraries");

		expect(await screen.findByText(/No libraries yet/)).toBeInTheDocument();
		expect(document.body).not.toHaveTextContent(/create|index/i);
	});
});

describe("/libraries", () => {
	stubEventSource();
	beforeEach(() => server.use(meAdminHandler));

	describe("scans", () => {
		const job = factory.scanJob({ id: "job-1", library_id: "lib-1" });

		/** Serve `latest()` as the library's latest scan job. */
		const serveScan = (latest: () => factory.ScanJob) =>
			http.get(`${BASE_URL}/v1/admin/libraries/:id/scan`, () =>
				HttpResponse.json(latest()),
			);

		it("shows a scan's progress and result as the stream reports them", async () => {
			const requests = recordRequests();
			let latest = job;
			serveLibraries(serveScan(() => latest));
			renderRoute("/libraries");
			expect(await screen.findByText("Scan queued")).toBeInTheDocument();
			expect(screen.getByTitle("Scan library")).toBeDisabled();
			const stream = FakeEventSource.current();
			const reads = requests.matching(
				"GET",
				"/v1/admin/libraries/lib-1/scan",
			).length;

			stream.send(factory.scanEvent(job, "started"));
			expect(await screen.findByText("Scanning...")).toBeInTheDocument();
			expect(screen.getByRole("progressbar")).not.toHaveAttribute("value");

			stream.send(
				factory.scanEvent(job, "progress", {
					total_count: 40,
					processed_count: 12,
				}),
			);
			expect(
				await screen.findByText("Scanning 12 of 40 files"),
			).toBeInTheDocument();
			expect(screen.getByRole("progressbar")).toHaveAttribute("value", "12");
			expect(screen.getByRole("progressbar")).toHaveAttribute("max", "40");
			// All of it came from the stream.
			expect(
				requests.matching("GET", "/v1/admin/libraries/lib-1/scan"),
			).toHaveLength(reads);

			const lists = requests.matching("GET", "/v1/libraries").length;
			const progress = factory.scanProgress({
				total_count: 40,
				processed_count: 40,
				added_count: 3,
				failed_count: 1,
			});
			latest = {
				...job,
				state: "succeeded",
				finished_at: new Date().toISOString(),
				progress,
			};
			stream.send(factory.scanEvent(job, "completed", progress));

			expect(
				await screen.findByText("Scanned: 3 added, 1 could not be read"),
			).toBeInTheDocument();
			expect(screen.queryByText("Scanning...")).not.toBeInTheDocument();
			expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
			expect(screen.getByTitle("Scan library")).toBeEnabled();
			// The library's own counts changed with it.
			await waitFor(() =>
				expect(
					requests.matching("GET", "/v1/libraries").length,
				).toBeGreaterThan(lists),
			);
		});

		it("says why a scan failed", async () => {
			let latest: factory.ScanJob = { ...job, state: "running" };
			serveLibraries(serveScan(() => latest));
			renderRoute("/libraries");
			await screen.findByText("Scanning...");

			latest = {
				...job,
				state: "failed",
				failure: "Library root path does not exist or is not a directory",
			};
			FakeEventSource.current().send(factory.scanEvent(job, "failed"));

			expect(
				await screen.findByText(/^Scan failed: Library root path/),
			).toBeInTheDocument();
			expect(screen.queryByText("Scanning...")).not.toBeInTheDocument();
		});

		it("does not call a scan that failed before a restart running", async () => {
			// What a failed scan leaves behind once the server forgot its job.
			server.use(
				http.get(`${BASE_URL}/v1/libraries`, () =>
					HttpResponse.json(
						factory.connection([
							{
								...testLibrary,
								last_scan_started_at: "2026-01-02T00:00:00Z",
								last_scan_finished_at: "2026-01-01T00:00:00Z",
							},
						]),
					),
				),
			);
			renderRoute("/libraries");

			expect(
				await screen.findByText("Last scan did not finish"),
			).toBeInTheDocument();
			expect(screen.queryByText("Scanning...")).not.toBeInTheDocument();
		});

		it("learns of a scan that ended while the stream was down", async () => {
			let latest: factory.ScanJob = { ...job, state: "running" };
			serveLibraries(serveScan(() => latest));
			renderRoute("/libraries");
			await screen.findByText("Scanning...");
			const stream = FakeEventSource.current();
			stream.open();
			stream.drop();

			latest = {
				...job,
				state: "succeeded",
				finished_at: new Date().toISOString(),
			};
			stream.open();

			expect(
				await screen.findByText("Scanned: no changes"),
			).toBeInTheDocument();
			expect(screen.queryByText("Scanning...")).not.toBeInTheDocument();
		});

		it("asks after a scan that has gone silent, in case it died", async () => {
			vi.useFakeTimers({ shouldAdvanceTime: true });
			try {
				let latest: factory.ScanJob = { ...job, state: "running" };
				serveLibraries(serveScan(() => latest));
				renderRoute("/libraries");
				await screen.findByText("Scanning...");

				latest = { ...job, state: "failed", failure: "internal error" };
				await vi.advanceTimersByTimeAsync(60_000);

				expect(
					await screen.findByText("Scan failed: internal error"),
				).toBeInTheDocument();
			} finally {
				vi.useRealTimers();
			}
		});

		it("asks the server when an earlier scan's end arrives late", async () => {
			let latest: factory.ScanJob = { ...job, state: "running" };
			serveLibraries(serveScan(() => latest));
			renderRoute("/libraries");
			await screen.findByText("Scanning, 0 files so far");

			latest = {
				...latest,
				progress: factory.scanProgress({ processed_count: 5 }),
			};
			FakeEventSource.current().send(
				factory.scanEvent({ id: "job-0", library_id: "lib-1" }, "failed"),
			);

			expect(
				await screen.findByText("Scanning, 5 files so far"),
			).toBeInTheDocument();
			expect(screen.queryByText(/Scan failed/)).not.toBeInTheDocument();
		});
	});

	it("deletes a library by id once confirmed, and reads the list again", async () => {
		const requests = recordRequests();
		let libraries = [testLibrary];
		serveLibraries(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				HttpResponse.json(factory.connection(libraries)),
			),
			http.delete(`${BASE_URL}/v1/admin/libraries/:id`, () => {
				libraries = [];
				return new HttpResponse(null, { status: 204 });
			}),
		);
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Delete library"));

		expect(
			await screen.findByText('Library "Movies" deleted'),
		).toBeInTheDocument();
		expect(await screen.findByText(/No libraries yet/)).toBeInTheDocument();
		expect(
			requests.matching("DELETE", "/v1/admin/libraries/lib-1"),
		).toHaveLength(1);
	});

	it("lists the libraries the server returns", async () => {
		serveLibraries();
		renderRoute("/libraries");

		expect(await screen.findByText("Movies")).toBeInTheDocument();
	});

	it("starts a scan against the library's own id and confirms it", async () => {
		const requests = recordRequests();
		serveLibraries();
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Scan library"));

		await waitFor(() =>
			expect(
				requests.matching("POST", "/v1/admin/libraries/lib-1/scan"),
			).toHaveLength(1),
		);
		expect(
			await screen.findByText(/Scan started for "Movies"/),
		).toBeInTheDocument();
	});

	it("reports a scan already running as information, not a failure", async () => {
		const requests = recordRequests();
		serveLibraries(
			http.post(`${BASE_URL}/v1/admin/libraries/:id/scan`, () =>
				problem(
					409,
					"A scan of this library is already queued or running",
					"#library-scan-in-progress",
				),
			),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Scan library"));

		expect(
			await screen.findByText('"Movies" is already being scanned'),
		).toBeInTheDocument();
		expect(screen.queryByText(/Failed to scan/)).not.toBeInTheDocument();
		// The list is read again, so the card can show the running scan.
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/libraries").length).toBeGreaterThan(
				1,
			),
		);
	});

	it("surfaces any other refused scan as an error toast", async () => {
		serveLibraries(
			http.post(`${BASE_URL}/v1/admin/libraries/:id/scan`, () =>
				problem(404, "No such library", "#library-not-found"),
			),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Scan library"));

		expect(
			await screen.findByText('Failed to scan "Movies": No such library'),
		).toBeInTheDocument();
	});

	it("surfaces a failed delete as an error toast rather than silently", async () => {
		serveLibraries(
			http.delete(`${BASE_URL}/v1/admin/libraries/:id`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		vi.stubGlobal(
			"confirm",
			vi.fn(() => true),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Delete library"));

		expect(
			await screen.findByText(/Failed to delete "Movies"/),
		).toBeInTheDocument();
	});

	it("does not delete anything when the confirmation is declined", async () => {
		const requests = recordRequests();
		serveLibraries();
		vi.stubGlobal(
			"confirm",
			vi.fn(() => false),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(await screen.findByTitle("Delete library"));

		await waitFor(() => expect(screen.getByText("Movies")).toBeInTheDocument());
		expect(requests.matching("DELETE", "/v1/admin/libraries/lib-1")).toEqual(
			[],
		);
	});

	it("shows the empty state and no cards when nothing is configured", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				HttpResponse.json(factory.connection([])),
			),
		);
		renderRoute("/libraries");

		expect(await screen.findByText(/No libraries yet/)).toBeInTheDocument();
	});

	it("surfaces a failed list as an error state with a retry", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		renderRoute("/libraries");

		expect(
			await screen.findByText(/Failed to load libraries/),
		).toBeInTheDocument();
	});

	// A 500's `detail` is diagnostic text that frequently interpolates an
	// internal error, so it is the one case where the server's own words are
	// deliberately not shown (NFR-108). The test above asserts the fallback;
	// this asserts that the internal message did not come with it.
	it("does not put a 500's internal message in front of a viewer", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/libraries`, () =>
				problem(500, "Database error: connection refused", "#internal"),
			),
		);
		renderRoute("/libraries");

		await screen.findByText(/Failed to load libraries/);
		expect(screen.queryByText(/connection refused/)).not.toBeInTheDocument();
	});

	// The bug this whole path existed to hide: every call site threw a
	// hardcoded string and discarded the body, so a viewer saw the same seven
	// words whichever of these came back.
	it("shows the server's own explanation for a client error", async () => {
		// Asserted on the create mutation, not on the list. `GET /v1/libraries`
		// reads a collection and parses no id, so this branch removed its 400
		// and 404 -- it declares 200/401/403/500 and has no coded client error
		// at all. The fixture this replaces served it a 400 about an invalid id,
		// a response that operation cannot produce, so it proved nothing about
		// what a viewer would ever see. `POST /v1/admin/libraries` does declare
		// a 400, and it is the one a person actually hits: a root path that is
		// not there.
		serveLibraries(
			http.post(`${BASE_URL}/v1/admin/libraries`, () =>
				problem(
					400,
					"/media/nope does not exist on the server",
					"#library-path-not-found",
				),
			),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(
			await screen.findByRole("button", { name: /Add Library/ }),
		);
		await user.type(screen.getByLabelText("Name"), "Shows");
		await user.type(screen.getByLabelText("Root Path"), "/media/nope");
		await user.click(screen.getByRole("button", { name: "Create" }));

		expect(
			await screen.findByText(/does not exist on the server/),
		).toBeInTheDocument();
	});

	it("creates a library from the form and refetches the list", async () => {
		const requests = recordRequests();
		serveLibraries();
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(
			await screen.findByRole("button", { name: /Add Library/ }),
		);
		await user.type(screen.getByLabelText("Name"), "Shows");
		await user.type(screen.getByLabelText("Root Path"), "/media/shows");
		await user.click(screen.getByRole("button", { name: "Create" }));

		await waitFor(() => {
			const posts = requests.matching("POST", "/v1/admin/libraries");
			expect(posts).toHaveLength(1);
			expect(posts[0].body).toEqual({
				name: "Shows",
				root_path: "/media/shows",
			});
		});
		// invalidateQueries triggers a refetch of the list.
		await waitFor(() =>
			expect(requests.matching("GET", "/v1/libraries").length).toBeGreaterThan(
				1,
			),
		);
	});

	it("surfaces a failed create as an error toast and keeps the form open", async () => {
		serveLibraries(
			http.post(`${BASE_URL}/v1/admin/libraries`, () =>
				problem(500, "boom", "#internal"),
			),
		);
		const user = userEvent.setup();
		renderRoute("/libraries");

		await user.click(
			await screen.findByRole("button", { name: /Add Library/ }),
		);
		await user.type(screen.getByLabelText("Name"), "Shows");
		await user.type(screen.getByLabelText("Root Path"), "/media/shows");
		await user.click(screen.getByRole("button", { name: "Create" }));

		expect(
			await screen.findByText(/Failed to create library/),
		).toBeInTheDocument();
		expect(screen.getByLabelText("Name")).toHaveValue("Shows");
	});
});
