/**
 * What the page needs to know about playback, worked out from the media
 * element's events.
 *
 * Vidstack's `<MediaPlayer>` cannot be driven in jsdom, so this is kept apart
 * from the component that wires it up: a state machine over plain method calls
 * and a `{currentTime, duration}` pair. It owns three rules:
 *
 * - **Where a source starts.** The start position is applied once per start,
 *   when both it and the source are known, whichever comes last, and never
 *   over a seek the viewer has made since.
 * - **Which positions are the viewer's.** Nothing is offered until the start
 *   has been applied and the viewer has played or sought, so opening a page
 *   never reports a position, and one still waiting for its resume point
 *   never overwrites it with the start.
 * - **What a stall is.** Waiting for data mid-play, and not the buffering that
 *   a start, a seek or a new source causes on purpose.
 */
import { RebufferDetector } from "@/lib/rebuffer";

/** The slice of Vidstack's player instance this reads and writes. */
export interface PlayerLike {
	currentTime: number;
	duration: number;
}

export interface PlaybackListener {
	/** Where the viewer is. `force` marks a moment worth reporting at once: a
	 * pause or a finished seek. */
	onPosition?(
		positionSecs: number,
		durationSecs: number | null,
		force: boolean,
	): void;
	/** The source played to its end. */
	onEnded?(durationSecs: number): void;
	/** Playback began: told once for each start, whether of a new source, of
	 * the same one put somewhere else, or again after it ended. */
	onStarted?(): void;
	/** The viewer wants to see the film and there is no picture yet: mid-play, which
	 * is a stall, or because it has just been started or put somewhere else. */
	onWaitStarted?(isStall: boolean): void;
	/** It goes on after a wait that was not a stall, or is wanted no longer. */
	onWaitEnded?(): void;
	/** A mid-play stall ended. Answers whether it counts against the version:
	 * false for one a smaller version would have had too. */
	// biome-ignore lint/suspicious/noConfusingVoidType: a listener that does not care says nothing.
	onStall?(durationMs: number): boolean | void;
	/** Stalls have been judged sustained. Told once per source, unless `excuse`
	 * is called: the latest of them was not the version's fault. */
	onSustainedStall?(excuse: () => void): void;
	/** Whether the viewer wants it playing: stalled still counts. */
	onPlayingChange?(isPlaying: boolean): void;
}

export interface PlaybackStart {
	src: string;
	/** Identifies one request to start somewhere. A new one restarts the same
	 * source at `startTime`. */
	startKey: number;
	/** Where to start, in seconds; null while that is not known yet. */
	startTime: number | null;
}

/** How often an open stall is judged again: one that never ends produces no
 * further events. */
const STALL_POLL_MS = 1_000;

/** A pause this close to the end is the end: the element pauses before it
 * says so, and the end is reported for itself. */
const END_MARGIN_SECS = 0.5;

/** How far time must move from where it stalled to count as playing again,
 * should `playing` never say so. The clock can creep, or be reported once
 * more, just after a stall begins. */
const RESUMED_AFTER_SECS = 0.25;

export class PlayerController {
	readonly #detector = new RebufferDetector();
	#src: string | null = null;
	#startKey: number | null = null;
	#startTime: number | null = null;
	#isReady = false;
	#isStartApplied = false;
	/** Whether applying the start must seek even to 0. */
	#isRestart = false;
	/** A seek of this controller's own is under way. */
	#isPositioning = false;
	/** Any seek is under way. */
	#isSeeking = false;
	/** Where the last seek landed. */
	#landedAt: number | null = null;
	#hasSought = false;
	/** The source has played since it was loaded. */
	#hasStarted = false;
	/** `onStarted` was told of this start. */
	#hasToldStarted = false;
	#wantsPlay = false;
	#isFilling = true;
	/** Playback was started or put somewhere else, and has yet to go on. */
	#isAwaitingPicture = false;
	#stalledSinceMs: number | null = null;
	#stalledAtSecs = 0;
	#hasToldSustained = false;
	#poll: ReturnType<typeof setInterval> | null = null;

	constructor(
		private readonly player: () => PlayerLike | null,
		private readonly listener: () => PlaybackListener,
		private readonly nowMs: () => number,
	) {}

	/** What should be playing. Called whenever any of it may have changed. */
	load({ src, startKey, startTime }: PlaybackStart): void {
		if (src !== this.#src) {
			this.#src = src;
			this.#isReady = false;
			this.#hasStarted = false;
			this.#isPositioning = false;
			this.#isSeeking = false;
			this.#landedAt = null;
			this.#isAwaitingPicture = false;
			this.#dropStall();
			this.#detector.reset();
			this.#hasToldSustained = false;
			// The element stops for a new source without saying `pause`.
			this.#setWantsPlay(false);
			this.#request(startKey, false);
		} else if (startKey !== this.#startKey) {
			this.#request(startKey, true);
		} else if (
			startTime !== this.#startTime &&
			startTime !== null &&
			this.#isStartApplied &&
			!this.#hasStarted &&
			!this.#hasSought
		) {
			// A better answer about where to start, and nothing to interrupt.
			this.#request(startKey, true);
		}
		this.#startTime = startTime;
		this.#applyStart();
	}

	canPlay(): void {
		this.#isReady = true;
		this.#applyStart();
	}

	play(): void {
		this.#setWantsPlay(true);
		if (!this.#hasStarted) this.#awaitPicture();
	}

	playing(): void {
		this.#setWantsPlay(true);
		this.#isFilling = false;
		this.#endStall();
		this.#endFirstWait();
		this.#hasStarted = true;
		this.#tellStarted();
	}

	pause(): void {
		// A paused viewer is not waiting on the network.
		this.#endStall();
		this.#endFirstWait();
		this.#setWantsPlay(false);
		const player = this.player();
		const isAtEnd =
			player !== null &&
			player.duration > 0 &&
			player.currentTime >= player.duration - END_MARGIN_SECS;
		if (!isAtEnd) this.#offerPosition(true);
	}

	seeking(): void {
		this.#endStall();
		this.#isFilling = true;
		this.#isSeeking = true;
		if (this.#isPositioning) return;
		this.#hasSought = true;
		if (this.#wantsPlay) this.#awaitPicture();
	}

	seeked(): void {
		this.#isSeeking = false;
		this.#landedAt = this.player()?.currentTime ?? null;
		if (this.#isPositioning) {
			this.#isPositioning = false;
			return;
		}
		this.#offerPosition(true);
	}

	timeUpdate(): void {
		if (
			this.#hasStarted &&
			this.#wantsPlay &&
			!this.#isSeeking &&
			this.player()?.currentTime !== this.#landedAt
		) {
			// Time moving on from where a seek landed is playback, whether or not
			// `playing` said so: a seek inside the buffer produces no such event.
			this.#isFilling = false;
			this.#endFirstWait();
			this.#tellStarted();
			const moved = (this.player()?.currentTime ?? 0) - this.#stalledAtSecs;
			if (moved >= RESUMED_AFTER_SECS) this.#endStall();
		}
		this.#offerPosition(false);
	}

	waiting(): void {
		if (
			this.#isFilling ||
			!this.#hasStarted ||
			!this.#wantsPlay ||
			this.#stalledSinceMs !== null
		) {
			return;
		}
		const now = this.nowMs();
		this.#stalledSinceMs = now;
		this.#stalledAtSecs = this.player()?.currentTime ?? 0;
		this.listener().onWaitStarted?.(true);
		this.#judge(this.#detector.stallStarted(now));
		this.#poll = setInterval(
			() => this.#judge(this.#detector.poll(this.nowMs())),
			STALL_POLL_MS,
		);
	}

	ended(): void {
		this.#endStall();
		this.#setWantsPlay(false);
		this.#hasToldStarted = false;
		this.listener().onEnded?.(this.player()?.duration ?? 0);
	}

	/** The source failed, or the player is going away. */
	stop(): void {
		this.#dropStall();
	}

	#request(startKey: number, isRestart: boolean): void {
		this.#startKey = startKey;
		this.#isStartApplied = false;
		this.#isRestart = isRestart;
		this.#hasSought = false;
		this.#hasToldStarted = false;
		this.#isFilling = true;
	}

	#applyStart(): void {
		const player = this.player();
		const target = this.#startTime;
		if (!this.#isReady || this.#isStartApplied || !player || target === null) {
			return;
		}
		this.#isStartApplied = true;
		// "From the beginning" must not seek a source that began there: it may
		// have been playing while its start was being asked about.
		if (this.#hasSought || (target <= 0 && !this.#isRestart)) return;
		if (Math.abs(player.currentTime - target) < 0.01) return;
		this.#isPositioning = true;
		player.currentTime = target;
	}

	#offerPosition(force: boolean): void {
		const player = this.player();
		if (
			!player ||
			!this.#isStartApplied ||
			this.#isPositioning ||
			!(this.#hasStarted || this.#hasSought)
		) {
			return;
		}
		const { currentTime, duration } = player;
		this.listener().onPosition?.(
			currentTime,
			Number.isFinite(duration) && duration > 0 ? duration : null,
			force,
		);
	}

	#tellStarted(): void {
		if (this.#hasToldStarted) return;
		this.#hasToldStarted = true;
		this.listener().onStarted?.();
	}

	#setWantsPlay(wantsPlay: boolean): void {
		if (this.#wantsPlay === wantsPlay) return;
		this.#wantsPlay = wantsPlay;
		this.listener().onPlayingChange?.(wantsPlay);
	}

	#judge(isSustained: boolean): void {
		if (!isSustained || this.#hasToldSustained) return;
		this.#hasToldSustained = true;
		const src = this.#src;
		this.listener().onSustainedStall?.(() => {
			if (src === this.#src) this.#excuseStall();
		});
	}

	#endStall(): void {
		const since = this.#stalledSinceMs;
		if (since === null) return;
		this.#dropStall();
		const now = this.nowMs();
		if (this.listener().onStall?.(now - since) === false) this.#excuseStall();
		this.#judge(this.#detector.stallEnded(now));
	}

	#awaitPicture(): void {
		if (this.#isAwaitingPicture) return;
		this.#isAwaitingPicture = true;
		this.listener().onWaitStarted?.(false);
	}

	#endFirstWait(): void {
		if (!this.#isAwaitingPicture) return;
		this.#isAwaitingPicture = false;
		this.listener().onWaitEnded?.();
	}

	#excuseStall(): void {
		this.#detector.excuseStall();
		this.#hasToldSustained = false;
	}

	#dropStall(): void {
		this.#stalledSinceMs = null;
		if (this.#poll !== null) clearInterval(this.#poll);
		this.#poll = null;
	}
}
