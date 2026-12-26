/**
 * The unsent playback positions, kept across page loads.
 *
 * The browser counterpart of `beam-client-core/src/progress/queue.rs`, with
 * its bounds and backoff and tested against its cases. Two things differ,
 * both because the server keeps one position per *title*:
 *
 * - The core holds one entry per file; this holds one per title, so an unsent
 *   position in part 1 cannot be retried over the one since sent for part 2.
 * - Each entry remembers what the server last knew of the title
 *   (`serverPlayedAt`), so a retry can tell that another device has moved on
 *   since (`isSuperseded`).
 */

/** Most entries held before the oldest is evicted. */
export const MAX_ENTRIES = 256;

/** How long an unsent position stays worth sending: thirty days. */
export const MAX_AGE_SECS = 30 * 24 * 60 * 60;

/** Refusals of the position itself after which it is abandoned. */
export const MAX_REJECTIONS = 8;

const MAX_BACKOFF_EXPONENT = 6;

/** How long an entry waits after its `attempts`th failed send: 2 s, 4 s, ...
 * capped at 64 s. */
export function backoffSecs(attempts: number): number {
	return 2 ** Math.min(attempts, MAX_BACKOFF_EXPONENT);
}

/** What a failed send says about the position it carried: `rejected`, the
 * server refused it and will again; `undelivered`, it got no verdict. */
export type SendFailure = "rejected" | "undelivered";

/** Where the viewer is, in one title. */
export interface ProgressSample {
	/** The movie or episode: what the server keeps the position for. */
	titleId: string;
	/** The movie or show whose document carries that title's state. */
	mediaId: string;
	fileId: string;
	positionSecs: number;
	durationSecs: number | null;
	/** The title's `last_played_at` when this was taken; null if never. */
	serverPlayedAt: string | null;
}

/** One unsent position. */
export interface QueuedProgress extends ProgressSample {
	capturedAtSecs: number;
	/** Failed sends of any kind, which drive the backoff. */
	attempts: number;
	/** Those that refused the position itself, which retire it. */
	rejections: number;
	/** The earliest time worth retrying. */
	notBeforeSecs: number;
}

/** Whether the server has heard about the title since the position was taken:
 * from another device, or in a send whose answer never arrived. The stored
 * time is compared loosely because the server may round what it stores. */
export function isSuperseded(
	entry: Pick<ProgressSample, "serverPlayedAt">,
	serverPlayedAt: string | null | undefined,
): boolean {
	if (!serverPlayedAt) return false;
	if (!entry.serverPlayedAt) return true;
	return Date.parse(serverPlayedAt) - Date.parse(entry.serverPlayedAt) > 1_000;
}

export type QueueStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** One user's unsent positions. */
export class ProgressQueue {
	readonly #key: string;
	/** What storage would not take, held for this page alone. */
	#unstored: QueuedProgress[] | null = null;

	constructor(
		userId: string,
		private readonly storage: QueueStorage,
		private readonly nowSecs: () => number,
	) {
		this.#key = `beam:progress-queue:${userId}`;
	}

	/** Every entry still worth sending, oldest first. */
	load(): QueuedProgress[] {
		const now = this.nowSecs();
		return this.#read()
			.filter(
				(entry) =>
					now - entry.capturedAtSecs < MAX_AGE_SECS &&
					entry.rejections < MAX_REJECTIONS,
			)
			.sort((a, b) => a.capturedAtSecs - b.capturedAtSecs);
	}

	/** Hold a position taken now, in place of any held for the title. */
	enqueue(sample: ProgressSample): QueuedProgress {
		const entry: QueuedProgress = {
			...sample,
			capturedAtSecs: this.nowSecs(),
			attempts: 0,
			rejections: 0,
			notBeforeSecs: 0,
		};
		const others = this.load().filter((e) => e.titleId !== sample.titleId);
		this.#write([...others, entry].slice(-MAX_ENTRIES));
		return entry;
	}

	/** The unsent position held for a title, if one is worth sending. */
	find(titleId: string): QueuedProgress | null {
		return this.load().find((entry) => entry.titleId === titleId) ?? null;
	}

	/** Forget a position once it is settled, unless a newer one replaced it. */
	settle(sent: QueuedProgress): void {
		this.#write(this.load().filter((entry) => !isSameSample(entry, sent)));
	}

	/** The server just answered for a title with `playedAt`, so a newer position
	 * already held was taken knowing it, not before it. */
	rebase(titleId: string, playedAt: string): void {
		this.#write(
			this.load().map((entry) =>
				entry.titleId === titleId
					? { ...entry, serverPlayedAt: playedAt }
					: entry,
			),
		);
	}

	/** Entries due now, oldest first. */
	ready(): QueuedProgress[] {
		const now = this.nowSecs();
		return this.load().filter((entry) => entry.notBeforeSecs <= now);
	}

	/** Back an entry off after a failed send; only a refusal moves it toward
	 * being abandoned. Nothing happens if a newer position replaced it. */
	recordFailure(
		failed: QueuedProgress,
		kind: SendFailure,
		retryAfterSecs: number | null,
	): void {
		const now = this.nowSecs();
		this.#write(
			this.load()
				.map((entry) => {
					if (!isSameSample(entry, failed)) return entry;
					const attempts = entry.attempts + 1;
					return {
						...entry,
						attempts,
						rejections: entry.rejections + (kind === "rejected" ? 1 : 0),
						notBeforeSecs: now + (retryAfterSecs ?? backoffSecs(attempts)),
					};
				})
				.filter((entry) => entry.rejections < MAX_REJECTIONS),
		);
	}

	/** When the first held entry falls due, or null when none is held. */
	nextDueSecs(): number | null {
		const due = this.load().map((entry) => entry.notBeforeSecs);
		return due.length > 0 ? Math.min(...due) : null;
	}

	/** What storage holds. Entries that cannot be read are dropped at the next
	 * write: they hold nothing that pressing play does not regenerate. */
	#read(): QueuedProgress[] {
		if (this.#unstored) return this.#unstored;
		try {
			const parsed: unknown = JSON.parse(
				this.storage.getItem(this.#key) ?? "[]",
			);
			return Array.isArray(parsed) ? parsed.filter(isQueuedProgress) : [];
		} catch {
			return [];
		}
	}

	#write(entries: QueuedProgress[]): void {
		try {
			if (entries.length === 0) this.storage.removeItem(this.#key);
			else this.storage.setItem(this.#key, JSON.stringify(entries));
			this.#unstored = null;
		} catch {
			// Storage is full or disabled: retries still work until the page
			// goes, and only the one across a page load is lost.
			this.#unstored = entries;
		}
	}
}

function isSameSample(a: QueuedProgress, b: QueuedProgress): boolean {
	return (
		a.titleId === b.titleId &&
		a.fileId === b.fileId &&
		a.positionSecs === b.positionSecs &&
		a.capturedAtSecs === b.capturedAtSecs
	);
}

function isQueuedProgress(value: unknown): value is QueuedProgress {
	if (typeof value !== "object" || value === null) return false;
	const entry = value as Record<string, unknown>;
	return (
		typeof entry.titleId === "string" &&
		typeof entry.mediaId === "string" &&
		typeof entry.fileId === "string" &&
		(entry.serverPlayedAt === null ||
			typeof entry.serverPlayedAt === "string") &&
		(entry.durationSecs === null || typeof entry.durationSecs === "number") &&
		[
			entry.positionSecs,
			entry.capturedAtSecs,
			entry.attempts,
			entry.rejections,
			entry.notBeforeSecs,
		].every((number) => typeof number === "number")
	);
}
