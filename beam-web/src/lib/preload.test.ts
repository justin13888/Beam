import { HttpResponse, http } from "msw";
import { describe, expect, it, vi } from "vitest";
import { BASE_URL } from "@/test/handlers";
import { server } from "@/test/server";
import {
	NextEpisode,
	OPENING_BYTES,
	type PreloadFacts,
	preloadStep,
} from "./preload";

/** Twenty minutes, a minute from its end and all here. */
const ENDING: PreloadFacts = {
	positionMs: 1_140_000,
	durationMs: 1_200_000,
	bufferedToMs: 1_200_000,
	autoplaysNext: true,
	isMetered: false,
	isStruggling: false,
};

// The core's own cases: `capability/preload.rs` in beam-client-core.
describe("preloadStep", () => {
	it.each([
		[0, 60_000, "nothing"],
		[1_079_999, 1_139_999, "nothing"],
		[1_080_000, 1_140_000, "choose_version"],
		[1_080_000, 1_198_999, "choose_version"],
		[1_080_000, 1_199_000, "read_opening"],
		[1_200_000, 1_200_000, "read_opening"],
		[600_000, 1_200_000, "nothing"],
	])("at %s ms, buffered to %s, is %s", (positionMs, bufferedToMs, step) => {
		expect(preloadStep({ ...ENDING, positionMs, bufferedToMs })).toBe(step);
	});

	it.each<Partial<PreloadFacts>>([
		{ autoplaysNext: false },
		{ isMetered: true },
		{ isStruggling: true },
		{ durationMs: 0 },
	])("is nothing with %o", (facts) => {
		expect(preloadStep({ ...ENDING, ...facts })).toBe("nothing");
	});
});

describe("NextEpisode", () => {
	const URL = `${BASE_URL}/v1/files/next/stream`;

	/** A stream that sends a little and then nothing more. */
	function endlessStream() {
		const read = vi.fn<(range: string | null) => void>();
		const calledOff = vi.fn();
		server.use(
			http.get(URL, ({ request }) => {
				read(request.headers.get("range"));
				request.signal.addEventListener("abort", calledOff);
				const body = new ReadableStream({
					start: (controller) => controller.enqueue(new Uint8Array(8)),
				});
				return new HttpResponse(body, { status: 206 });
			}),
		);
		return { read, calledOff };
	}

	it("chooses once, and reads the opening once", async () => {
		const { read } = endlessStream();
		const choose = vi.fn(async () => URL);
		const next = new NextEpisode(choose);
		next.prepare("choose_version");
		next.prepare("choose_version");
		next.prepare("read_opening");
		next.prepare("read_opening");
		await vi.waitFor(() =>
			expect(read.mock.calls).toEqual([[`bytes=0-${OPENING_BYTES - 1}`]]),
		);
		expect(choose).toHaveBeenCalledTimes(1);
		next.drop();
	});

	it("is called off when it is no longer wanted, and begins again when it is", async () => {
		const { read, calledOff } = endlessStream();
		const next = new NextEpisode(async () => URL);
		next.prepare("read_opening");
		await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(1));
		next.prepare("nothing");
		await vi.waitFor(() => expect(calledOff).toHaveBeenCalledTimes(1));

		next.prepare("read_opening");
		await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(2));
		next.drop();
	});

	it("reads nothing where it was called off while choosing", async () => {
		const { read } = endlessStream();
		let choose = (_url: string) => {};
		const chosen = new Promise<string>((resolve) => {
			choose = resolve;
		});
		const next = new NextEpisode(() => chosen);
		next.prepare("read_opening");
		next.drop();
		choose(URL);
		await chosen;
		await Promise.resolve();
		expect(read).not.toHaveBeenCalled();
	});
});
