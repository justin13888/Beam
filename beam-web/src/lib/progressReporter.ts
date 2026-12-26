/**
 * Sending the viewer's position to `PUT /v1/files/{file_id}/progress`, and
 * retrying what could not be sent.
 *
 * Every position is held in the user's `ProgressQueue` before it is sent and
 * let go when the server answers, so a lost connection, a closed page or a
 * refusal leaves it to be retried. At most one request per title is in flight,
 * and the newest position goes next, so positions reach the server in the
 * order they were taken.
 */
import type { components } from "@/api.gen";
import { apiClient } from "@/lib/apiClient";
import {
	isSuperseded,
	ProgressQueue,
	type ProgressSample,
	type QueuedProgress,
	type QueueStorage,
	type SendFailure,
} from "@/lib/progressQueue";

type UserTitleState = components["schemas"]["UserTitleState"];

export type SendResult =
	| { ok: true; state: UserTitleState }
	| { ok: false; kind: SendFailure; retryAfterSecs: number | null };

/** The requests a reporter makes, apart so the retry rules can be tested
 * without them. */
export interface ProgressTransport {
	send(
		entry: ProgressSample,
		options: { keepalive: boolean; signal: AbortSignal },
	): Promise<SendResult>;
	/** Whether a position that waited may still be sent: `superseded` when the
	 * server has heard about the title since, `unavailable` when the session is
	 * no longer this user's or the server cannot be asked. */
	check(
		entry: ProgressSample,
		signal: AbortSignal,
	): Promise<"current" | "superseded" | "unavailable">;
}

/** Told what the server holds for a title after it accepts a position. */
export type AcceptedListener = (
	sample: ProgressSample,
	state: UserTitleState,
) => void;

/** Reports one user's positions, until `close`. */
export class ProgressReporter {
	readonly #queue: ProgressQueue;
	/** The request in flight for each title. */
	readonly #sending = new Map<string, AbortController>();
	readonly #deliveries = new Set<Promise<boolean>>();
	/** Each title's `last_played_at`, as the server last answered it. */
	readonly #serverPlayedAt = new Map<string, string>();
	readonly #listeners = new Set<AcceptedListener>();
	#timer: ReturnType<typeof setTimeout> | null = null;
	#closed = false;

	constructor(
		readonly userId: string,
		private readonly transport: ProgressTransport,
		storage: QueueStorage,
		private readonly nowSecs: () => number,
	) {
		this.#queue = new ProgressQueue(userId, storage, nowSecs);
		this.#schedule();
	}

	/** Report a position. `keepalive` is for a page that is going away: it
	 * overtakes a request in flight, which may not outlive the page. */
	report(
		sample: ProgressSample,
		{ keepalive = false }: { keepalive?: boolean } = {},
	): void {
		if (this.#closed) return;
		const answered = this.#serverPlayedAt.get(sample.titleId);
		this.#queue.enqueue({
			...sample,
			serverPlayedAt: later(sample.serverPlayedAt, answered ?? null),
		});
		if (keepalive) this.#abort(sample.titleId);
		const delivery = this.#deliver(sample.titleId, {
			keepalive,
			waited: false,
		});
		this.#deliveries.add(delivery);
		void delivery.finally(() => this.#deliveries.delete(delivery));
	}

	/** The position held for a title that the server may not have yet. */
	pending(titleId: string): QueuedProgress | null {
		return this.#closed ? null : this.#queue.find(titleId);
	}

	subscribe(listener: AcceptedListener): () => void {
		this.#listeners.add(listener);
		return () => this.#listeners.delete(listener);
	}

	/** Try everything that is waiting, now: the connection came back. */
	retryNow(): void {
		void this.#drain({ dueOnly: false });
	}

	/** Wait for the requests in flight, but no longer than `timeoutMs`. */
	async settle(timeoutMs: number): Promise<void> {
		let timer: ReturnType<typeof setTimeout> | undefined;
		await Promise.race([
			Promise.allSettled(this.#deliveries),
			new Promise((resolve) => {
				timer = setTimeout(resolve, timeoutMs);
			}),
		]);
		clearTimeout(timer);
	}

	/** Send nothing more. What is unsent stays under this user's own key for
	 * the next time they sign in here. */
	close(): void {
		this.#closed = true;
		if (this.#timer !== null) clearTimeout(this.#timer);
		this.#timer = null;
		for (const titleId of [...this.#sending.keys()]) this.#abort(titleId);
		this.#listeners.clear();
	}

	#abort(titleId: string): void {
		this.#sending.get(titleId)?.abort();
		this.#sending.delete(titleId);
	}

	/** Send a title's newest position, and any taken while it was being sent.
	 * Answers whether the server took them all. */
	async #deliver(
		titleId: string,
		{ keepalive, waited }: { keepalive: boolean; waited: boolean },
	): Promise<boolean> {
		let unchecked = waited;
		// The request in flight sends the newest position when it is done.
		if (this.#sending.has(titleId)) return true;
		const controller = new AbortController();
		const { signal } = controller;
		this.#sending.set(titleId, controller);
		let delivered = true;
		let entry = this.#queue.find(titleId);
		while (entry && delivered) {
			if (unchecked) {
				const verdict = await this.transport.check(entry, signal);
				if (signal.aborted) return false;
				if (verdict === "superseded") {
					this.#queue.settle(entry);
					entry = this.#queue.find(titleId);
					continue;
				}
				if (verdict === "unavailable") {
					this.#queue.recordFailure(entry, "undelivered", null);
					delivered = false;
					break;
				}
				unchecked = false;
				// A newer position may have been taken while asking.
				entry = this.#queue.find(titleId) ?? entry;
			}
			const result = await this.transport.send(entry, { keepalive, signal });
			if (signal.aborted) return false;
			if (result.ok) {
				this.#accept(entry, result.state);
			} else {
				this.#queue.recordFailure(entry, result.kind, result.retryAfterSecs);
				delivered = false;
			}
			const next = this.#queue.find(titleId);
			// A position taken since is not held to the failed one's backoff.
			if (next && next.attempts === 0) delivered = true;
			entry = next;
		}
		this.#sending.delete(titleId);
		this.#schedule();
		return delivered;
	}

	#accept(entry: QueuedProgress, state: UserTitleState): void {
		this.#queue.settle(entry);
		if (state.last_played_at) {
			this.#serverPlayedAt.set(entry.titleId, state.last_played_at);
			this.#queue.rebase(entry.titleId, state.last_played_at);
		}
		for (const listener of this.#listeners) listener(entry, state);
	}

	async #drain({ dueOnly }: { dueOnly: boolean }): Promise<void> {
		const entries = dueOnly ? this.#queue.ready() : this.#queue.load();
		for (const { titleId } of entries) {
			if (this.#closed) return;
			// One failure says enough about the server to stop asking for now.
			if (!(await this.#deliver(titleId, { keepalive: false, waited: true })))
				break;
		}
		this.#schedule();
	}

	#schedule(): void {
		if (this.#closed) return;
		if (this.#timer !== null) clearTimeout(this.#timer);
		this.#timer = null;
		const waiting = this.#queue
			.load()
			.filter((entry) => !this.#sending.has(entry.titleId))
			.map((entry) => entry.notBeforeSecs);
		if (waiting.length === 0) return;
		// At least a second, so an entry left due behind one that failed is not
		// retried in a tight loop. At most an hour, inside `setTimeout`'s range.
		const waitSecs = Math.min(
			Math.max(Math.min(...waiting) - this.nowSecs(), 1),
			3600,
		);
		this.#timer = setTimeout(() => {
			this.#timer = null;
			void this.#drain({ dueOnly: true });
		}, waitSecs * 1000);
	}
}

function later(a: string | null, b: string | null): string | null {
	if (!a || !b) return a ?? b;
	return Date.parse(a) >= Date.parse(b) ? a : b;
}

/** Whether the server's answer is about the request itself, so the same one
 * fails the same way: the core's `BeamError::is_permanent`. Not a session to
 * renew (401), a limit that passes (429, 408), or the server failing. */
export function isPermanentRefusal(status: number): boolean {
	if (status === 401 || status === 408 || status === 429) return false;
	return status === 501 || (status >= 400 && status < 500);
}

/** `Retry-After` in seconds. A browser shows it only on the app's own origin,
 * and the date form is left to the backoff. */
function retryAfterSecs(response: Response): number | null {
	const value = response.headers.get("retry-after");
	return value && /^\d+$/.test(value.trim()) ? Number(value) : null;
}

/** The state of one movie or episode in a title's document. */
export function titleStateIn(
	media: components["schemas"]["MediaMetadata"],
	titleId: string,
): UserTitleState | null {
	if (media.media_type === "movie") {
		return media.id === titleId ? (media.user_state ?? null) : null;
	}
	return (
		media.seasons
			.flatMap((season) => season.episodes)
			.find((episode) => episode.id === titleId)?.user_state ?? null
	);
}

/** The document with one of its titles' state replaced. */
export function withTitleState(
	media: components["schemas"]["MediaMetadata"],
	titleId: string,
	state: UserTitleState,
): components["schemas"]["MediaMetadata"] {
	if (media.media_type === "movie") {
		return media.id === titleId ? { ...media, user_state: state } : media;
	}
	return {
		...media,
		seasons: media.seasons.map((season) => ({
			...season,
			episodes: season.episodes.map((episode) =>
				episode.id === titleId ? { ...episode, user_state: state } : episode,
			),
		})),
	};
}

/** The real requests, as `userId`. */
export function apiTransport(userId: string): ProgressTransport {
	return {
		async send({ fileId, positionSecs, durationSecs }, { keepalive, signal }) {
			try {
				const { data, response } = await apiClient.PUT(
					"/v1/files/{file_id}/progress",
					{
						params: { path: { file_id: fileId } },
						body: { position_secs: positionSecs, duration_secs: durationSecs },
						credentials: "include",
						keepalive,
						signal,
					},
				);
				if (data) return { ok: true, state: data };
				return {
					ok: false,
					kind: isPermanentRefusal(response.status)
						? "rejected"
						: "undelivered",
					retryAfterSecs: retryAfterSecs(response),
				};
			} catch {
				return { ok: false, kind: "undelivered", retryAfterSecs: null };
			}
		},
		async check({ mediaId, titleId, serverPlayedAt }, signal) {
			try {
				// The cookie decides whose position a report is, and another tab
				// may have signed someone else in while this one waited.
				const me = await apiClient.GET("/v1/me", {
					credentials: "include",
					signal,
				});
				if (me.data?.id !== userId) return "unavailable";
				const media = await apiClient.GET("/v1/media/{id}", {
					params: { path: { id: mediaId } },
					credentials: "include",
					signal,
				});
				if (!media.data) {
					// A title that is gone is the server's to refuse.
					return isPermanentRefusal(media.response.status)
						? "current"
						: "unavailable";
				}
				const state = titleStateIn(media.data, titleId);
				return isSuperseded({ serverPlayedAt }, state?.last_played_at)
					? "superseded"
					: "current";
			} catch {
				return "unavailable";
			}
		},
	};
}

let current: ProgressReporter | null = null;

/** Listeners that outlive any one reporter: a session check opens and closes
 * them under a page that stays mounted. */
const acceptedListeners = new Set<AcceptedListener>();

/** `userId` is signed in: report for them, and retry what they left unsent.
 * Only the session (`hooks/auth.tsx`) opens one, so nothing else can report
 * for a user who has gone. */
export function openProgressReporter(userId: string): void {
	if (current?.userId === userId) return;
	closeProgressReporter();
	current = new ProgressReporter(
		userId,
		apiTransport(userId),
		localStorage,
		() => Date.now() / 1000,
	);
	current.subscribe((sample, state) => {
		for (const listener of acceptedListeners) listener(sample, state);
	});
}

/** The reporter for `userId`, or null once they are not who is signed in. */
export function progressReporterFor(
	userId: string | null | undefined,
): ProgressReporter | null {
	return current !== null && current.userId === userId ? current : null;
}

/** Nobody is signed in, or it is no longer known who is. */
export function closeProgressReporter(): void {
	current?.close();
	current = null;
}

/** Hear what the server holds after it accepts any position. */
export function onProgressAccepted(listener: AcceptedListener): () => void {
	acceptedListeners.add(listener);
	return () => {
		acceptedListeners.delete(listener);
	};
}
