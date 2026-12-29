import { beforeEach, describe, expect, it } from "vitest";
import { RebufferDetector, STALLED_MS_TO_TRIP, WINDOW_MS } from "./rebuffer";

// The core's own cases: `capability/rebuffer.rs` in beam-client-core.

let detector: RebufferDetector;

beforeEach(() => {
	detector = new RebufferDetector();
});

/** A stall of `lengthMs` beginning at `atMs`, reported start and end. */
function stall(atMs: number, lengthMs: number): boolean {
	detector.stallStarted(atMs);
	return detector.stallEnded(atMs + lengthMs);
}

describe("RebufferDetector", () => {
	it("takes a single short stall for noise", () => {
		expect(stall(10_000, 3_000)).toBe(false);
		expect(detector.poll(30_000)).toBe(false);
	});

	it("takes two stalls in a minute for noise", () => {
		expect(stall(0, 2_000)).toBe(false);
		expect(stall(20_000, 2_000)).toBe(false);
	});

	it("leaves out a stall that was over as the window opened", () => {
		detector.stallStarted(10_000);
		detector.stallEnded(10_000);
		stall(40_000, 1_000);
		expect(detector.stallStarted(10_000 + WINDOW_MS)).toBe(false);
	});

	it("trips on the start of the third stall within a minute", () => {
		stall(0, 1_000);
		stall(20_000, 1_000);
		expect(detector.stallStarted(40_000)).toBe(true);
	});

	it("never adds up stalls spread beyond the window", () => {
		for (let minute = 0; minute < 10; minute++) {
			expect(stall(minute * 61_000, 2_000)).toBe(false);
		}
	});

	it("trips on a poll for one stall that will not end", () => {
		expect(detector.stallStarted(5_000)).toBe(false);
		expect(detector.poll(5_000 + STALLED_MS_TO_TRIP - 1)).toBe(false);
		expect(detector.poll(5_000 + STALLED_MS_TO_TRIP)).toBe(true);
	});

	it("accumulates stalled time across two stalls", () => {
		expect(stall(0, 8_000)).toBe(false);
		expect(detector.stallStarted(30_000)).toBe(false);
		expect(detector.poll(36_999)).toBe(false);
		expect(detector.poll(37_000)).toBe(true);
	});

	it("counts only the part of a stall inside the window", () => {
		stall(0, 10_000);
		detector.stallStarted(56_000);
		expect(detector.poll(64_000)).toBe(false);
	});

	it("counts a stall reported twice once", () => {
		detector.stallStarted(0);
		detector.stallStarted(500);
		detector.stallEnded(1_000);
		expect(stall(10_000, 1_000)).toBe(false);
	});

	it("changes nothing for an end without a start", () => {
		expect(detector.stallEnded(1_000)).toBe(false);
		stall(2_000, 1_000);
		expect(stall(4_000, 1_000)).toBe(false);
	});

	it("holds an end earlier than its start at zero length", () => {
		detector.stallStarted(20_000);
		expect(detector.stallEnded(0)).toBe(false);
		expect(detector.poll(20_000 + STALLED_MS_TO_TRIP)).toBe(false);
	});

	it("forgets a stall that was excused, and the verdict it caused", () => {
		stall(0, 1_000);
		stall(10_000, 1_000);
		expect(detector.stallStarted(20_000)).toBe(true);
		detector.excuseStall();
		expect(detector.stallEnded(25_000)).toBe(false);
		expect(detector.poll(25_000)).toBe(false);
		expect(detector.stallStarted(30_000)).toBe(true);
	});

	it("stays tripped until reset", () => {
		detector.stallStarted(0);
		expect(detector.poll(STALLED_MS_TO_TRIP)).toBe(true);
		detector.stallEnded(STALLED_MS_TO_TRIP + 1);
		const later = STALLED_MS_TO_TRIP + 10 * WINDOW_MS;
		expect(detector.poll(later)).toBe(true);

		detector.reset();
		expect(detector.poll(later)).toBe(false);
	});
});
