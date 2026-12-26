import { beforeEach, describe, expect, it } from "vitest";
import {
	isSuperseded,
	MAX_AGE_SECS,
	MAX_ENTRIES,
	MAX_REJECTIONS,
	ProgressQueue,
	type ProgressSample,
	type QueueStorage,
} from "./progressQueue";

// The core's own cases (`progress/queue.rs` in beam-client-core), over a
// queue keyed by title, then the two rules that keying adds.

const KEY = "beam:progress-queue:user-1";

let now: number;
let stored: Map<string, string>;
let storage: QueueStorage;
let queue: ProgressQueue;

beforeEach(() => {
	now = 1_000;
	stored = new Map();
	storage = {
		getItem: (key) => stored.get(key) ?? null,
		setItem: (key, value) => void stored.set(key, value),
		removeItem: (key) => void stored.delete(key),
	};
	queue = open();
});

function open(userId = "user-1") {
	return new ProgressQueue(userId, storage, () => now);
}

function sample(titleId: string, positionSecs: number): ProgressSample {
	return {
		titleId,
		mediaId: titleId,
		fileId: `file-${titleId}`,
		positionSecs,
		durationSecs: 7_200,
		serverPlayedAt: null,
	};
}

describe("ProgressQueue", () => {
	it("keeps a position across a reload", () => {
		queue.enqueue(sample("t1", 120));
		expect(open().load()).toMatchObject([{ titleId: "t1", positionSecs: 120 }]);
	});

	it("replaces a title's position with a newer one, and keeps other titles", () => {
		queue.enqueue(sample("t1", 120));
		queue.enqueue(sample("t2", 60));
		now += 10;
		queue.enqueue(sample("t1", 300));
		expect(queue.load().map((e) => [e.titleId, e.positionSecs])).toEqual([
			["t2", 60],
			["t1", 300],
		]);
	});

	it("forgets only what was sent, and clears its key when empty", () => {
		const first = queue.enqueue(sample("t1", 120));
		const second = queue.enqueue(sample("t2", 60));
		queue.settle(first);
		expect(queue.load().map((e) => e.titleId)).toEqual(["t2"]);
		queue.settle(second);
		expect(stored.has(KEY)).toBe(false);
	});

	it("keeps a position for a month and no longer", () => {
		queue.enqueue(sample("t1", 120));
		now += MAX_AGE_SECS - 1;
		expect(queue.load()).toHaveLength(1);
		now += 1;
		expect(queue.load()).toHaveLength(0);
		expect(queue.find("t1")).toBeNull();
	});

	it("abandons a position the server keeps refusing", () => {
		const entry = queue.enqueue(sample("t1", 120));
		for (let i = 0; i < MAX_REJECTIONS - 1; i++) {
			queue.recordFailure(entry, "rejected", null);
		}
		expect(queue.load()).toHaveLength(1);
		queue.recordFailure(entry, "rejected", null);
		expect(queue.load()).toHaveLength(0);
		expect(stored.has(KEY)).toBe(false);
	});

	it("backs off through an outage without ever abandoning the position", () => {
		const entry = queue.enqueue(sample("t1", 120));
		const waits: number[] = [];
		for (let i = 0; i < 4 * MAX_REJECTIONS; i++) {
			queue.recordFailure(entry, "undelivered", null);
			const due = queue.nextDueSecs() ?? Number.NaN;
			waits.push(due - now);
			expect(queue.ready()).toHaveLength(0);
			now = due;
		}
		expect(waits.slice(0, 6)).toEqual([2, 4, 8, 16, 32, 64]);
		expect(waits.slice(6).every((wait) => wait === 64)).toBe(true);
		expect(queue.ready()).toHaveLength(1);
	});

	it("waits as long as the server asked rather than its own backoff", () => {
		const entry = queue.enqueue(sample("t1", 120));
		queue.recordFailure(entry, "undelivered", 300);
		now += 299;
		expect(queue.ready()).toHaveLength(0);
		now += 1;
		expect(queue.ready()).toHaveLength(1);
	});

	it("answers when the first held position falls due", () => {
		expect(queue.nextDueSecs()).toBeNull();
		queue.recordFailure(queue.enqueue(sample("t1", 1)), "undelivered", 500);
		queue.recordFailure(queue.enqueue(sample("t2", 1)), "undelivered", 90);
		expect(queue.nextDueSecs()).toBe(now + 90);
	});

	it("evicts the oldest past its bound", () => {
		for (let i = 0; i < MAX_ENTRIES + 10; i++) {
			queue.enqueue(sample(`t${i}`, 1));
			now += 1;
		}
		expect(queue.load()).toHaveLength(MAX_ENTRIES);
		expect(queue.load()[0].titleId).toBe("t10");
	});

	it.each([
		["not JSON", "{not json"],
		["not a list", '{"titleId":"t1"}'],
		["entries it cannot read", '[{"titleId":"t1"},null,7]'],
	])("discards a stored queue that is %s and works on", (_, raw) => {
		stored.set(KEY, raw);
		expect(queue.load()).toEqual([]);
		queue.enqueue(sample("t1", 1));
		expect(queue.load()).toHaveLength(1);
	});

	it("still holds positions for the page when storage refuses them", () => {
		storage.setItem = () => {
			throw new DOMException("full", "QuotaExceededError");
		};
		queue.enqueue(sample("t1", 120));
		expect(queue.find("t1")?.positionSecs).toBe(120);
	});

	it("keeps each user's positions apart", () => {
		queue.enqueue(sample("t1", 120));
		expect(open("user-2").load()).toEqual([]);
	});

	it("does not let a finished send touch the newer position that replaced it", () => {
		const sent = queue.enqueue(sample("t1", 120));
		now += 5;
		queue.enqueue(sample("t1", 300));

		queue.recordFailure(sent, "undelivered", null);
		expect(queue.ready()).toMatchObject([{ positionSecs: 300, attempts: 0 }]);
		queue.settle(sent);
		expect(queue.find("t1")?.positionSecs).toBe(300);
	});
});

describe("isSuperseded", () => {
	const before = "2026-01-01T00:00:00Z";
	const after = "2026-01-01T00:05:00Z";

	it.each([
		["the server never heard of the title", null, null, false],
		["the server knows no more than it did", before, before, false],
		[
			"the server rounded what it stored",
			before,
			"2026-01-01T00:00:00.4Z",
			false,
		],
		["another device has played it since", before, after, true],
		["another device started it since", null, after, true],
	])("when %s: %s, %s", (_, known, answered, expected) => {
		expect(isSuperseded({ serverPlayedAt: known }, answered)).toBe(expected);
	});
});
