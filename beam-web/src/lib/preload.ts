/**
 * When to get the next episode ready, and doing so.
 *
 * `preloadStep` is the browser counterpart of
 * `beam-client-core/src/capability/preload.rs`, with its figures and tested
 * against its cases. Nothing is reported for an episode made ready: it was not
 * played.
 */

const CHOOSE_BEFORE_END_MS = 120_000;
const END_MARGIN_MS = 1_000;

/** How much of the next episode is read: its header and first seconds. */
export const OPENING_BYTES = 4 * 1024 * 1024;

export interface PreloadFacts {
	positionMs: number;
	durationMs: number;
	/** How far the episode is buffered, from its beginning. */
	bufferedToMs: number;
	/** Whether another episode follows and plays by itself. */
	autoplaysNext: boolean;
	isMetered: boolean;
	/** Whether the current episode has stalled or is recovering. */
	isStruggling: boolean;
}

export type PreloadStep = "nothing" | "choose_version" | "read_opening";

/** How ready the next episode should be just now. */
export function preloadStep(facts: PreloadFacts): PreloadStep {
	const { positionMs, durationMs, bufferedToMs } = facts;
	if (
		durationMs <= 0 ||
		!facts.autoplaysNext ||
		facts.isMetered ||
		facts.isStruggling ||
		durationMs - positionMs > CHOOSE_BEFORE_END_MS
	) {
		return "nothing";
	}
	return bufferedToMs + END_MARGIN_MS >= durationMs
		? "read_opening"
		: "choose_version";
}

/** Gets one episode ready, as far as it is told to and no further. */
export class NextEpisode {
	#work: AbortController | null = null;
	#chosen: Promise<string | null> | null = null;
	#isRead = false;

	/** `chooseUrl` picks the version as playback will, and answers the address
	 * its stream has. */
	constructor(private readonly chooseUrl: () => Promise<string | null>) {}

	prepare(step: PreloadStep): void {
		if (step === "nothing") {
			this.drop();
			return;
		}
		this.#work ??= new AbortController();
		this.#chosen ??= this.chooseUrl().catch(() => null);
		if (step === "read_opening" && !this.#isRead) {
			this.#isRead = true;
			void this.#readOpening(this.#chosen, this.#work.signal);
		}
	}

	/** Stop, and begin again if asked to later. */
	drop(): void {
		this.#work?.abort();
		this.#work = null;
		this.#chosen = null;
		this.#isRead = false;
	}

	/** Read for the browser's own cache, which is where the player will look. */
	async #readOpening(
		chosen: Promise<string | null>,
		signal: AbortSignal,
	): Promise<void> {
		try {
			const url = await chosen;
			if (url === null || signal.aborted) return;
			const response = await fetch(url, {
				credentials: "include",
				headers: { Range: `bytes=0-${OPENING_BYTES - 1}` },
				signal,
			});
			// The whole file, from something without ranges, is not wanted.
			if (response.status !== 206) await response.body?.cancel();
			else await response.arrayBuffer();
		} catch {
			// The episode is read when it plays, as it would have been.
		}
	}
}
