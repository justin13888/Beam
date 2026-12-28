import { renderHook, waitFor } from "@testing-library/react";
import { HttpResponse, http } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BEFORE_SIGN_OUT_EVENT } from "@/hooks/auth";
import type { ProgressSample } from "@/lib/progressQueue";
import {
	closeProgressReporter,
	openProgressReporter,
	progressReporterFor,
} from "@/lib/progressReporter";
import { BASE_URL } from "@/test/handlers";
import { recordRequests } from "@/test/requests";
import { server } from "@/test/server";
import { usePlaybackBeacon } from "./usePlaybackBeacon";

beforeEach(() => openProgressReporter("user-1"));

afterEach(() => {
	closeProgressReporter();
	vi.restoreAllMocks();
});

function at(positionSecs: number, fileId = "file-1"): ProgressSample {
	return {
		titleId: "title-1",
		mediaId: "title-1",
		fileId,
		positionSecs,
		durationSecs: 100,
		serverPlayedAt: null,
	};
}

/** The positions sent for a file, in order. */
function recordPositions(fileId = "file-1") {
	const requests = recordRequests();
	return () =>
		requests
			.matching("PUT", `/v1/files/${fileId}/progress`)
			.map((r) => (r.body as { position_secs: number })?.position_secs);
}

/** Wait until the server has answered everything reported. */
async function delivered() {
	await waitFor(() =>
		expect(progressReporterFor("user-1")?.pending("title-1")).toBeNull(),
	);
}

describe("usePlaybackBeacon", () => {
	it("reports nothing with nobody signed in", async () => {
		const requests = recordRequests();
		const { result } = renderHook(() => usePlaybackBeacon(null));
		result.current.report(at(10), true);
		expect(requests.all()).toEqual([]);
	});

	it("reports the first position at once, as the file's progress", async () => {
		const requests = recordRequests();
		const { result } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(5));
		await waitFor(() => {
			const puts = requests.matching("PUT", "/v1/files/file-1/progress");
			expect(puts).toHaveLength(1);
			expect(puts[0].body).toEqual({ position_secs: 5, duration_secs: 100 });
		});
	});

	it("then reports every fifteen seconds of playback, or when forced", async () => {
		const positions = recordPositions();
		const { result } = renderHook(() => usePlaybackBeacon("user-1"));
		for (const [secs, force] of [
			[5, false],
			[10, false],
			[21, false],
			[22, true],
			[22, true],
			[23, false],
		] as const) {
			result.current.report(at(secs), force);
			await delivered();
		}
		expect(positions()).toEqual([5, 21, 22]);
	});

	it("reports another file's first position at once", async () => {
		const positions = recordPositions("file-2");
		const { result } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(50));
		result.current.report(at(51, "file-2"));
		await waitFor(() => expect(positions()).toEqual([51]));
	});

	it.each([
		["the page is left", () => window.dispatchEvent(new Event("pagehide"))],
		[
			"the page is hidden",
			() => {
				vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
				document.dispatchEvent(new Event("visibilitychange"));
			},
		],
		[
			"a sign-out begins",
			() => window.dispatchEvent(new Event(BEFORE_SIGN_OUT_EVENT)),
		],
	])("sends the newest position when %s, once", async (_, leave) => {
		const positions = recordPositions();
		const { result } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(5));
		await delivered();
		result.current.report(at(12));
		leave();
		leave();
		await waitFor(() => expect(positions()).toEqual([5, 12]));
		await delivered();
	});

	it("sends with keepalive as the page goes, so the request outlives it", async () => {
		// Read from the requests handed to `fetch`: keepalive is an instruction
		// to the browser, so nothing on the wire carries it.
		const sent = vi.spyOn(globalThis, "fetch");
		const kept = () =>
			sent.mock.calls.map(([request]) => (request as Request).keepalive);
		server.use(
			http.put(`${BASE_URL}/v1/files/:id/progress`, () => HttpResponse.error()),
		);
		const { result } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(5));
		result.current.report(at(12));
		window.dispatchEvent(new Event("pagehide"));
		await waitFor(() => expect(kept()).toEqual([false, true]));
	});

	it("sends the newest position when the player goes", async () => {
		const positions = recordPositions();
		const { result, unmount } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(5));
		await delivered();
		result.current.report(at(12));
		unmount();
		await waitFor(() => expect(positions()).toEqual([5, 12]));
	});

	it("does not send a position that was discarded", async () => {
		const positions = recordPositions();
		const { result, unmount } = renderHook(() => usePlaybackBeacon("user-1"));
		result.current.report(at(5));
		await delivered();
		result.current.report(at(12));
		result.current.discard();
		unmount();
		await delivered();
		expect(positions()).toEqual([5]);
	});

	it("sends nothing for a user another has replaced", async () => {
		const requests = recordRequests();
		const { result, unmount } = renderHook(() => usePlaybackBeacon("user-1"));
		openProgressReporter("user-2");
		result.current.report(at(12), true);
		unmount();
		expect(requests.all()).toEqual([]);
	});
});
