/**
 * Telling a connection that cannot keep up from a stall that is only noise.
 *
 * The browser counterpart of `beam-client-core/src/capability/rebuffer.rs`,
 * with its thresholds and tested against its cases. A pure state machine over
 * monotonic timestamps the caller supplies. The caller reports only
 * mid-playback stalls: buffering at start-up, after a seek or after a switch
 * is the player filling an empty buffer on purpose.
 */

/** How far back the detector looks. */
export const WINDOW_MS = 60_000;

/** Stalls beginning within the window that make rebuffering sustained. */
export const STALLS_TO_TRIP = 3;

/** Time stalled within the window, in one stall or several, that makes
 * rebuffering sustained. */
export const STALLED_MS_TO_TRIP = 15_000;

interface Stall {
	startedMs: number;
	/** Null while the stall is still in progress. */
	endedMs: number | null;
}

/** Whether the current file is rebuffering persistently enough to abandon.
 * Each event answers the verdict, which holds until `reset`. */
export class RebufferDetector {
	#stalls: Stall[] = [];
	#sustained = false;

	/** Playback stalled waiting for data. A second start while a stall is open
	 * is the same stall reported twice. */
	stallStarted(nowMs: number): boolean {
		const last = this.#stalls.at(-1);
		if (!last || last.endedMs !== null) {
			this.#stalls.push({ startedMs: nowMs, endedMs: null });
		}
		return this.poll(nowMs);
	}

	/** Playback resumed. Without an open stall this changes nothing. */
	stallEnded(nowMs: number): boolean {
		const last = this.#stalls.at(-1);
		if (last?.endedMs === null) {
			last.endedMs = Math.max(nowMs, last.startedMs);
		}
		return this.poll(nowMs);
	}

	/** Re-judge without a new event: a stall that never ends produces none. */
	poll(nowMs: number): boolean {
		if (this.#sustained) return true;
		const windowStart = Math.max(0, nowMs - WINDOW_MS);
		this.#stalls = this.#stalls.filter(
			(stall) => stall.endedMs === null || stall.endedMs > windowStart,
		);
		const startedInWindow = this.#stalls.filter(
			(stall) => stall.startedMs >= windowStart,
		).length;
		const stalledMs = this.#stalls.reduce((total, stall) => {
			const from = Math.max(stall.startedMs, windowStart);
			const to = Math.min(stall.endedMs ?? nowMs, nowMs);
			return total + Math.max(0, to - from);
		}, 0);
		this.#sustained =
			startedInWindow >= STALLS_TO_TRIP || stalledMs >= STALLED_MS_TO_TRIP;
		return this.#sustained;
	}

	/** The latest stall was an outage or a slow decoder: forget it, and the
	 * verdict it may have caused. */
	excuseStall(): void {
		this.#stalls.pop();
		this.#sustained = false;
	}

	/** Forget everything, because a different file is now playing. */
	reset(): void {
		this.#stalls = [];
		this.#sustained = false;
	}
}
