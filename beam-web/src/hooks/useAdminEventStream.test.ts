import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import { createElement, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FakeEventSource, stubEventSource } from "@/test/eventSource";
import * as factory from "@/test/factories";
import { BASE_URL } from "@/test/handlers";
import { problem } from "@/test/problem";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";
import { useAdminEventStream } from "./useAdminEventStream";

function renderFeed(enabled = true) {
	const client = new QueryClient({
		defaultOptions: { queries: { retry: false } },
	});
	const rendered = renderHook(() => useAdminEventStream(enabled), {
		wrapper: ({ children }: { children: ReactNode }) =>
			createElement(QueryClientProvider, { client }, children),
	});
	return {
		...rendered,
		ids: () => rendered.result.current.events.map((event) => event.id),
	};
}

/** Serve `items` as the history, oldest first as the server sends it. */
function serveHistory(items: factory.AdminEvent[]) {
	server.use(
		http.get(`${BASE_URL}/v1/admin/events`, () =>
			HttpResponse.json(factory.connection(items)),
		),
	);
}

const at = (second: number) =>
	new Date(Date.UTC(2026, 0, 1, 0, 0, second)).toISOString();

describe("useAdminEventStream", () => {
	stubEventSource();
	afterEach(() => {
		vi.useRealTimers();
		vi.restoreAllMocks();
	});

	it("asks for nothing when disabled", () => {
		const requests = recordRequests();
		renderFeed(false);
		expect(FakeEventSource.instances).toHaveLength(0);
		expect(requests.all()).toEqual([]);
	});

	it("sends the session cookie with the stream, and closes it on unmount", () => {
		const { unmount } = renderFeed();
		const source = FakeEventSource.current();
		expect(source.url).toBe(`${BASE_URL}/v1/admin/events/stream`);
		expect(source.withCredentials).toBe(true);

		unmount();
		expect(source.readyState).toBe(FakeEventSource.CLOSED);
	});

	it("opens with the history, newest first, before the stream does", async () => {
		serveHistory([
			factory.adminEvent({ id: "old", occurred_at: at(1) }),
			factory.adminEvent({ id: "new", occurred_at: at(2) }),
		]);
		const { ids, result } = renderFeed();

		await waitFor(() => expect(ids()).toEqual(["new", "old"]));
		expect(result.current.connected).toBe(false);
	});

	it("shows an event that is both live and in the history once", async () => {
		const both = factory.adminEvent({ id: "both", occurred_at: at(2) });
		serveHistory([factory.adminEvent({ id: "old", occurred_at: at(1) }), both]);
		const { ids } = renderFeed();
		const source = FakeEventSource.current();
		source.send(both);
		source.send(factory.adminEvent({ id: "live", occurred_at: at(3) }));

		await waitFor(() => expect(ids()).toEqual(["live", "both", "old"]));
	});

	it("keeps live events and says so when the history cannot be read", async () => {
		server.use(
			http.get(`${BASE_URL}/v1/admin/events`, () =>
				problem(503, "down", "about:blank"),
			),
		);
		const { ids, result } = renderFeed();
		FakeEventSource.current().send(factory.adminEvent({ id: "live" }));

		await waitFor(() =>
			expect(result.current.historyError?.message).toBe(
				"Failed to load recent events",
			),
		);
		expect(ids()).toEqual(["live"]);
	});

	it("shows a scan as its latest report, so its progress pushes nothing out", () => {
		const { ids } = renderFeed();
		const source = FakeEventSource.current();
		const job = factory.scanJob({ id: "job-1" });
		source.send(factory.adminEvent({ id: "system", occurred_at: at(0) }));
		for (let n = 1; n <= 200; n++) {
			source.send(
				factory.scanEvent(
					job,
					"progress",
					{ processed_count: n },
					{ occurred_at: at(n) },
				),
			);
		}

		expect(ids()).toEqual(["job-1-progress-200", "system"]);
	});

	it("bounds each category without evicting another", () => {
		const { result } = renderFeed();
		const source = FakeEventSource.current();
		source.send(factory.adminEvent({ id: "system", occurred_at: at(0) }));
		for (let n = 1; n <= 101; n++) {
			source.send(
				factory.adminEvent({
					id: `title-${n}`,
					category: "enrichment",
					occurred_at: at(n),
				}),
			);
		}

		const kept = result.current.events.map((event) => event.id);
		expect(kept).toHaveLength(101);
		expect(kept[0]).toBe("title-101");
		expect(kept).not.toContain("title-1");
		expect(kept.at(-1)).toBe("system");
	});

	it.each([
		["not JSON", "{"],
		["not an event", '"hello"'],
		[
			"an event with no usable time",
			JSON.stringify(factory.adminEvent({ occurred_at: "yesterday" })),
		],
		[
			"a scan report without its counts",
			JSON.stringify({
				...factory.adminEvent(),
				scan: { job_id: "job-1", phase: "progress" },
			}),
		],
	])("ignores a message that is %s and keeps listening", (_, data) => {
		vi.spyOn(console, "error").mockImplementation(() => {});
		const { ids } = renderFeed();
		const source = FakeEventSource.current();

		source.sendRaw(data);
		expect(ids()).toEqual([]);

		source.send(factory.adminEvent({ id: "good" }));
		expect(ids()).toEqual(["good"]);
	});

	it("reads what it missed when a dropped stream comes back", async () => {
		const { ids, result } = renderFeed();
		const source = FakeEventSource.current();
		source.open();
		expect(result.current.connected).toBe(true);

		source.drop();
		expect(result.current.connected).toBe(false);
		serveHistory([factory.adminEvent({ id: "missed" })]);
		source.open();

		await waitFor(() => expect(ids()).toEqual(["missed"]));
		expect(result.current.connected).toBe(true);
		// The browser reconnected by itself; a second stream would double it.
		expect(FakeEventSource.instances).toHaveLength(1);
	});

	describe("a scan last seen running", () => {
		const job = factory.scanJob({ id: "job-1", state: "running" });

		/** Show `job` running beside another event, over an open stream. */
		function renderRunningScan() {
			const feed = renderFeed();
			const source = FakeEventSource.current();
			source.open();
			source.send(factory.adminEvent({ id: "system", occurred_at: at(0) }));
			source.send(
				factory.scanEvent(
					job,
					"progress",
					{},
					{ id: "scan", occurred_at: at(1) },
				),
			);
			expect(feed.ids()).toEqual(["scan", "system"]);
			return { ...feed, source };
		}

		function serveLatestScan(answer: () => Response) {
			server.use(
				http.get(
					`${BASE_URL}/v1/admin/libraries/${job.library_id}/scan`,
					answer,
				),
			);
		}

		it.each([
			[
				"ended",
				() =>
					HttpResponse.json(factory.scanJob({ ...job, state: "succeeded" })),
			],
			[
				"was followed by another",
				() => HttpResponse.json(factory.scanJob({ ...job, id: "job-2" })),
			],
			[
				"was forgotten by a restarted server",
				() => problem(404, "No scan", "#scan-not-found"),
			],
			[
				"lost its library",
				() => problem(404, "No library", "#library-not-found"),
			],
		])("goes when the stream reopens if it %s meanwhile", async (_, answer) => {
			const { ids, source } = renderRunningScan();
			source.drop();
			serveLatestScan(answer);
			source.open();

			await waitFor(() => expect(ids()).toEqual(["system"]));
		});

		it.each([
			["is still running", () => HttpResponse.json(job)],
			["cannot be read", () => problem(503, "down", "about:blank")],
		])("stays when the stream reopens if it %s", async (_, answer) => {
			const { ids, source } = renderRunningScan();
			const answered = vi.fn(answer);
			source.drop();
			serveLatestScan(answered);
			source.open();

			await waitFor(() => expect(answered).toHaveBeenCalledOnce());
			await act(() => new Promise((resolve) => setImmediate(resolve)));
			expect(ids()).toEqual(["scan", "system"]);
		});

		it("goes after a silent minute if it died without saying so", async () => {
			vi.useFakeTimers({ shouldAdvanceTime: true });
			const requests = recordRequests();
			serveLatestScan(() =>
				HttpResponse.json(factory.scanJob({ ...job, state: "failed" })),
			);
			const { ids, source } = renderRunningScan();
			const reads = () =>
				requests.matching("GET", `/v1/admin/libraries/${job.library_id}/scan`)
					.length;

			// A report restarts the wait.
			await act(() => vi.advanceTimersByTimeAsync(40_000));
			source.send(
				factory.scanEvent(
					job,
					"progress",
					{},
					{ id: "later", occurred_at: at(2) },
				),
			);
			await act(() => vi.advanceTimersByTimeAsync(40_000));
			expect(reads()).toBe(0);
			expect(ids()).toEqual(["later", "system"]);

			await act(() => vi.advanceTimersByTimeAsync(20_000));
			await waitFor(() => expect(ids()).toEqual(["system"]));
			expect(reads()).toBe(1);
		});

		it("goes after its own silent minute while another library's scan reports", async () => {
			vi.useFakeTimers({ shouldAdvanceTime: true });
			const requests = recordRequests();
			serveLatestScan(() =>
				HttpResponse.json(factory.scanJob({ ...job, state: "failed" })),
			);
			const other = factory.scanJob({
				id: "job-2",
				library_id: "22222222-2222-2222-2222-222222222222",
				state: "running",
			});
			const { ids, source } = renderRunningScan();
			const reportOther = (n: number) =>
				source.send(
					factory.scanEvent(
						other,
						"progress",
						{},
						{ id: `other-${n}`, occurred_at: at(1 + n) },
					),
				);

			reportOther(1);
			await act(() => vi.advanceTimersByTimeAsync(40_000));
			reportOther(2);
			await act(() => vi.advanceTimersByTimeAsync(20_000));

			await waitFor(() => expect(ids()).toEqual(["other-2", "system"]));
			// The scan still reporting was not asked about.
			expect(
				requests.matching(
					"GET",
					`/v1/admin/libraries/${other.library_id}/scan`,
				),
			).toHaveLength(0);
		});

		it("is not read again once unmounted", async () => {
			vi.useFakeTimers({ shouldAdvanceTime: true });
			const requests = recordRequests();
			const { unmount } = renderRunningScan();
			unmount();
			await vi.advanceTimersByTimeAsync(60_000);
			expect(
				requests.matching("GET", `/v1/admin/libraries/${job.library_id}/scan`),
			).toHaveLength(0);
		});
	});

	it("reopens a refused stream, waiting longer each time until one opens", () => {
		vi.useFakeTimers();
		const { result } = renderFeed();
		const opened = () => FakeEventSource.instances.length;

		FakeEventSource.current().refuse();
		vi.advanceTimersByTime(999);
		expect(opened()).toBe(1);
		vi.advanceTimersByTime(1);
		expect(opened()).toBe(2);

		FakeEventSource.current().refuse();
		vi.advanceTimersByTime(1_999);
		expect(opened()).toBe(2);
		vi.advanceTimersByTime(1);
		expect(opened()).toBe(3);

		FakeEventSource.current().open();
		expect(result.current.connected).toBe(true);
		FakeEventSource.current().refuse();
		vi.advanceTimersByTime(1_000);
		expect(opened()).toBe(4);
	});

	it("does not reopen a refused stream once unmounted", () => {
		vi.useFakeTimers();
		const { unmount } = renderFeed();
		FakeEventSource.current().refuse();
		unmount();
		vi.advanceTimersByTime(60_000);
		expect(FakeEventSource.instances).toHaveLength(1);
	});
});
