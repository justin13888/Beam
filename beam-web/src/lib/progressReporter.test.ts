import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as factory from "@/test/factories";
import type { ProgressSample } from "./progressQueue";
import {
	isPermanentRefusal,
	ProgressReporter,
	type ProgressTransport,
	type SendResult,
	titleStateIn,
} from "./progressReporter";

/** A transport whose answers the test gives one at a time. */
class Wire implements ProgressTransport {
	readonly sent: {
		positionSecs: number;
		fileId: string;
		keepalive: boolean;
	}[] = [];
	readonly checked: number[] = [];
	verdict: "current" | "superseded" | "unavailable" = "current";
	#answers: ((result: SendResult) => void)[] = [];

	send(
		{ positionSecs, fileId }: ProgressSample,
		{ keepalive }: { keepalive: boolean },
	) {
		this.sent.push({ positionSecs, fileId, keepalive });
		return new Promise<SendResult>((resolve) => this.#answers.push(resolve));
	}
	async check({ positionSecs }: ProgressSample) {
		this.checked.push(positionSecs);
		return this.verdict;
	}
	async answer(result: SendResult) {
		this.#answers.shift()?.(result);
		await vi.advanceTimersByTimeAsync(0);
	}
	accept(last_played_at = "2026-01-01T00:00:00Z") {
		return this.answer({
			ok: true,
			state: factory.userTitleState({ last_played_at }),
		});
	}
	fail(kind: "rejected" | "undelivered" = "undelivered") {
		return this.answer({ ok: false, kind, retryAfterSecs: null });
	}
	get positions() {
		return this.sent.map((s) => s.positionSecs);
	}
}

let wire: Wire;
let reporter: ProgressReporter;

function open(userId = "user-1") {
	return new ProgressReporter(
		userId,
		wire,
		localStorage,
		() => Date.now() / 1000,
	);
}

beforeEach(() => {
	vi.useFakeTimers();
	localStorage.clear();
	wire = new Wire();
	reporter = open();
});

afterEach(() => {
	reporter.close();
	localStorage.clear();
	vi.useRealTimers();
});

function at(
	positionSecs: number,
	overrides: Partial<ProgressSample> = {},
): ProgressSample {
	return {
		titleId: "title",
		mediaId: "title",
		fileId: "file",
		positionSecs,
		durationSecs: 100,
		serverPlayedAt: null,
		...overrides,
	};
}

describe("ProgressReporter", () => {
	it("sends one position at a time per title, then the newest", async () => {
		reporter.report(at(10));
		reporter.report(at(20));
		reporter.report(at(30));
		expect(wire.positions).toEqual([10]);

		await wire.accept();
		expect(wire.positions).toEqual([10, 30]);
		await wire.accept();
		expect(reporter.pending("title")).toBeNull();
	});

	it("retries a failed position after the backoff", async () => {
		reporter.report(at(10));
		await wire.fail();
		await vi.advanceTimersByTimeAsync(1_900);
		expect(wire.positions).toEqual([10]);
		await vi.advanceTimersByTimeAsync(200);
		expect(wire.positions).toEqual([10, 10]);

		await wire.accept();
		await vi.advanceTimersByTimeAsync(120_000);
		expect(wire.positions).toEqual([10, 10]);
	});

	it("never retries an older part's position over a newer part's", async () => {
		reporter.report(at(90, { fileId: "cd1" }));
		await wire.fail();
		reporter.report(at(5, { fileId: "cd2" }));
		await wire.accept();
		await vi.advanceTimersByTimeAsync(120_000);
		expect(wire.sent.map((s) => s.fileId)).toEqual(["cd1", "cd2"]);
	});

	it("drops a waiting position the server has moved past", async () => {
		reporter.report(at(10));
		await wire.fail();
		wire.verdict = "superseded";
		await vi.advanceTimersByTimeAsync(3_000);
		expect(wire.checked).toEqual([10]);
		expect(wire.positions).toEqual([10]);
		expect(reporter.pending("title")).toBeNull();
	});

	it("holds a position while the session is not known to be this user's", async () => {
		reporter.report(at(10));
		await wire.fail();
		wire.verdict = "unavailable";
		await vi.advanceTimersByTimeAsync(3_000);
		expect(wire.positions).toEqual([10]);

		wire.verdict = "current";
		await vi.advanceTimersByTimeAsync(5_000);
		expect(wire.positions).toEqual([10, 10]);
	});

	it("does not take its own accepted report for another device's", async () => {
		reporter.report(at(10));
		reporter.report(at(20));
		await wire.accept("2026-01-01T00:10:00Z");
		await wire.fail();
		// Taken before the first was answered, but the first is not news.
		expect(reporter.pending("title")).toMatchObject({
			positionSecs: 20,
			serverPlayedAt: "2026-01-01T00:10:00Z",
		});
	});

	it("overtakes the request in flight when the page is going", async () => {
		reporter.report(at(10));
		reporter.report(at(20), { keepalive: true });
		expect(wire.sent).toEqual([
			{ positionSecs: 10, fileId: "file", keepalive: false },
			{ positionSecs: 20, fileId: "file", keepalive: true },
		]);
		// The overtaken answer changes nothing.
		await wire.accept();
		expect(reporter.pending("title")?.positionSecs).toBe(20);
		await wire.accept();
		expect(reporter.pending("title")).toBeNull();
	});

	it("sends what the last page load left unsent, once it is checked", async () => {
		reporter.report(at(10));
		reporter.close();
		reporter = open();
		await vi.advanceTimersByTimeAsync(1_000);
		expect(wire.checked).toEqual([10]);
		expect(wire.positions).toEqual([10, 10]);
	});

	it("sends nothing for a user who has signed out, now or later", async () => {
		reporter.report(at(10));
		await wire.fail();
		reporter.close();
		reporter.report(at(20));
		const next = open("user-2");
		await vi.advanceTimersByTimeAsync(120_000);
		next.close();
		expect(wire.positions).toEqual([10]);
	});

	it("tries what is waiting at once when the connection returns", async () => {
		reporter.report(at(10));
		await wire.fail();
		reporter.retryNow();
		await vi.advanceTimersByTimeAsync(0);
		expect(wire.positions).toEqual([10, 10]);
	});

	it("tells subscribers what the server now holds", async () => {
		const listener = vi.fn();
		const unsubscribe = reporter.subscribe(listener);
		reporter.report(at(10));
		await wire.accept("2026-01-01T00:10:00Z");
		expect(listener).toHaveBeenCalledWith(
			expect.objectContaining({ titleId: "title", positionSecs: 10 }),
			expect.objectContaining({ last_played_at: "2026-01-01T00:10:00Z" }),
		);
		unsubscribe();
	});

	it("waits for a report in flight, but not forever", async () => {
		reporter.report(at(10));
		const settled = vi.fn();
		void reporter.settle(2_000).then(settled);
		await vi.advanceTimersByTimeAsync(1_999);
		expect(settled).not.toHaveBeenCalled();
		await vi.advanceTimersByTimeAsync(1);
		expect(settled).toHaveBeenCalled();

		const quick = vi.fn();
		void reporter.settle(2_000).then(quick);
		await wire.accept();
		expect(quick).toHaveBeenCalled();
	});
});

describe("isPermanentRefusal", () => {
	it.each([
		[400, true],
		[403, true],
		[404, true],
		[422, true],
		[501, true],
		[401, false],
		[408, false],
		[429, false],
		[500, false],
		[503, false],
	])("%i: %s", (status, permanent) => {
		expect(isPermanentRefusal(status)).toBe(permanent);
	});
});

describe("titleStateIn", () => {
	it("finds a movie's own state and an episode's within its show", () => {
		const state = factory.userTitleState({ position_secs: 9 });
		const movie = factory.movie({ id: "m", user_state: state });
		const show = factory.show({
			seasons: [
				factory.season({
					episodes: [factory.episode({ id: "e", user_state: state })],
				}),
			],
		});
		expect(titleStateIn({ media_type: "movie", ...movie }, "m")).toBe(state);
		expect(titleStateIn({ media_type: "movie", ...movie }, "x")).toBeNull();
		expect(titleStateIn({ media_type: "show", ...show }, "e")).toBe(state);
		expect(titleStateIn({ media_type: "show", ...show }, "x")).toBeNull();
	});
});
