/**
 * What to do when the bytes stop: try again quietly while there is film left
 * to play, then visibly, then stop and say why.
 *
 * `Recovery` and `stallCause` are the browser counterpart of
 * `beam-client-core/src/capability/recovery.rs`, with its figures and tested
 * against its cases. `PlaybackRecovery` applies them to a media element.
 */
import {
	classifyPlaybackFailure,
	type PlaybackFailure,
	type PlaybackFailureKind,
	playbackFailure,
	type StreamProbe,
} from "@/lib/playbackFailure";

const RETRY_DELAYS_MS = [1_000, 2_000, 4_000, 8_000];
export const GIVE_UP_MS = 60_000;
const EMPTY_BUFFER_MS = 500;
export const ASK_SERVER_AFTER_MS = 5_000;
export const ASK_SERVER_MS = 5_000;

/** Why a read failed. The first two may pass. */
export type ReadFailure = "no_answer" | "server_error" | "refused" | "missing";

export function readFailureForStatus(status: number): ReadFailure {
	if (status === 401 || status === 403) return "refused";
	if ([408, 425, 429].includes(status)) return "server_error";
	return status >= 400 && status < 500 ? "missing" : "server_error";
}

export type RecoveryStep =
	{ kind: "retry"; afterMs: number; isVisible: boolean } | { kind: "stop" };

export class Recovery {
	#attempts = 0;
	/** Since when there has been nothing left to play. */
	#emptySinceMs: number | null = null;

	/** A read failed at `nowMs` with `bufferedMs` of film left to play. */
	readFailed(
		nowMs: number,
		bufferedMs: number,
		failure: ReadFailure,
	): RecoveryStep {
		if (failure === "refused" || failure === "missing") {
			this.recovered();
			return { kind: "stop" };
		}
		const isVisible = bufferedMs < EMPTY_BUFFER_MS;
		if (isVisible) {
			this.#emptySinceMs ??= nowMs;
			if (nowMs - this.#emptySinceMs >= GIVE_UP_MS) {
				this.recovered();
				return { kind: "stop" };
			}
		} else {
			this.#emptySinceMs = null;
		}
		const last = RETRY_DELAYS_MS.length - 1;
		const afterMs = RETRY_DELAYS_MS[Math.min(this.#attempts, last)];
		this.#attempts += 1;
		return { kind: "retry", afterMs, isVisible };
	}

	/** The device has a network again: whether a read is waiting for its next
	 * attempt, which should then be made at once. */
	networkReturned(): boolean {
		const isWaiting = this.#attempts > 0;
		this.#attempts = 0;
		return isWaiting;
	}

	recovered(): void {
		this.#attempts = 0;
		this.#emptySinceMs = null;
	}
}

/** What a stall is waiting for. Only the first is helped by a smaller
 * version. */
export type StallCause = "slow_link" | "outage" | "decoder";

/** More than a player needs to go on. */
const ENOUGH_MS = 6_000;

export function stallCause(
	bufferedMs: number,
	isReachable: boolean | null,
): StallCause {
	if (bufferedMs >= ENOUGH_MS) return "decoder";
	return isReachable === false ? "outage" : "slow_link";
}

export interface RecoveryHost {
	nowMs(): number;
	/** How much film is left to play, in milliseconds. */
	bufferedMs(): number;
	/** What the server says of the stream now. */
	ask(): Promise<StreamProbe>;
	/** Whether to say that playback is reconnecting. */
	onReconnecting(isReconnecting: boolean): void;
	/** Load the stream again where playback stands. Answers whether that will
	 * play, rather than wait for the viewer. */
	reload(): boolean;
	/** Whether the player is paused only until somebody else is ready, and is
	 * then to go on. */
	isHeld(): boolean;
	stop(failure: PlaybackFailure): void;
}

/**
 * The recovery of one player.
 *
 * A media element says little: it may fail, or only wait, on a connection that
 * will never bring another byte. So a wait of a few seconds is asked about at
 * the server itself, and an element that cannot go on is loaded again once the
 * server answers -- never before, since what it last showed stays on the screen
 * until then.
 */
export class PlaybackRecovery {
	readonly #rule = new Recovery();
	readonly #host: RecoveryHost;
	/** What the wait under way is for; null while there is none. */
	#stall: StallCause | null = null;
	/** Whether it is one, and not the wait after a seek. */
	#isStall = false;
	/** Playback is being recovered: until it plays, a failure is one more. */
	#isRecovering = false;
	/** The stream is to be loaded again once the server answers. What the
	 * viewer does meanwhile does not mend it. */
	#isReloadDue = false;
	#timer: ReturnType<typeof setTimeout> | null = null;
	/** Raised by whatever makes an answer still to come of no use. */
	#turn = 0;
	#retries = 0;

	constructor(host: RecoveryHost) {
		this.#host = host;
	}

	/** Failed reads tried again so far. */
	get retries(): number {
		return this.#retries;
	}

	/** Whether playback waits, or is being recovered. */
	get isStruggling(): boolean {
		return (this.#stall !== null && this.#isStall) || this.#isRecovering;
	}

	get isRecovering(): boolean {
		return this.#isRecovering;
	}

	/** The picture waits for data: in a stall, or after a seek. */
	waitStarted(isStall: boolean): void {
		this.#isStall = isStall;
		this.#stall = this.#isReloadDue
			? "outage"
			: stallCause(this.#host.bufferedMs(), null);
		// The next attempt asks the server for itself.
		if (!this.#isReloadDue) this.#askLater();
	}

	/** The wait is over: `goesOn` where there is a picture, and not where the
	 * player was paused or went elsewhere. That ends no recovery while the
	 * stream is yet to be loaded again, nor while the player is only held. */
	waitEnded(goesOn: boolean): void {
		const isYetToPlay =
			this.#isReloadDue || (this.#isRecovering && this.#host.isHeld());
		if (!goesOn && isYetToPlay) this.#stall = null;
		else this.recovered();
	}

	/** `waitEnded`, for a stall. Answers what it had waited for. */
	stallEnded(goesOn: boolean): StallCause {
		const cause = this.#stall ?? "slow_link";
		this.waitEnded(goesOn);
		return cause;
	}

	/** Stalls have been judged sustained: what they wait for, asked of the
	 * server where that is not known. */
	async causeOfStalls(): Promise<StallCause> {
		if (this.#stall === "outage" || this.#isRecovering) return "outage";
		const bufferedMs = this.#host.bufferedMs();
		if (stallCause(bufferedMs, null) === "decoder") return "decoder";
		const { status } = await this.#host.ask();
		return stallCause(bufferedMs, status !== "unreachable");
	}

	/** The element failed for `kind`. Answers whether that is being taken care
	 * of: a failure that asking again could change, while playing. */
	failed(kind: PlaybackFailureKind): boolean {
		if (kind !== "network" && kind !== "server") return false;
		this.#readFailed(kind);
		return true;
	}

	/** A read behind the element failed and is being tried again there. */
	readFailedBehind(isVisible: boolean): void {
		this.#retries += 1;
		if (!isVisible) return;
		if (this.#stall) this.#stall = "outage";
		this.#host.onReconnecting(true);
	}

	/** Reads behind the element go through again. A wait under way ends for
	 * itself, once there is a picture. */
	readsGoOnBehind(): void {
		if (this.#stall === null) this.recovered();
	}

	/** The device has a network again. A wait that began on the old one would
	 * go on for as long as TCP takes to notice. */
	networkReturned(): void {
		const isWaiting = this.#rule.networkReturned();
		const isStalled = this.#stall !== null && this.#stall !== "decoder";
		if (isWaiting || isStalled) void this.#tryAgain();
	}

	/** Playback goes on, or something else plays. */
	recovered(): void {
		this.#turn += 1;
		this.#clearTimer();
		this.#rule.recovered();
		this.#stall = null;
		this.#isRecovering = false;
		this.#isReloadDue = false;
		this.#host.onReconnecting(false);
	}

	#clearTimer(): void {
		if (this.#timer !== null) clearTimeout(this.#timer);
		this.#timer = null;
	}

	#after(ms: number, act: () => void): void {
		this.#clearTimer();
		this.#timer = setTimeout(act, ms);
	}

	#askLater(): void {
		this.#after(ASK_SERVER_AFTER_MS, async () => {
			const turn = this.#turn;
			const { status } = await this.#host.ask();
			if (turn !== this.#turn) return;
			if (status === "unreachable") this.#readFailed("network");
			else this.#askLater();
		});
	}

	#readFailed(kind: "network" | "server"): void {
		this.#turn += 1;
		this.#isRecovering = true;
		this.#isReloadDue = true;
		if (this.#stall && kind === "network") this.#stall = "outage";
		const step = this.#rule.readFailed(
			this.#host.nowMs(),
			this.#host.bufferedMs(),
			kind === "network" ? "no_answer" : "server_error",
		);
		if (step.kind === "stop") {
			this.#stop(kind);
			return;
		}
		this.#retries += 1;
		if (step.isVisible) this.#host.onReconnecting(true);
		this.#after(step.afterMs, () => void this.#tryAgain());
	}

	#stop(kind: PlaybackFailureKind): void {
		this.recovered();
		this.#host.stop(playbackFailure(kind));
	}

	async #tryAgain(): Promise<void> {
		this.#turn += 1;
		const turn = this.#turn;
		this.#clearTimer();
		const probe = await this.#host.ask();
		if (turn !== this.#turn) return;
		if (typeof probe.status === "number" && probe.status < 400) {
			this.#isRecovering = true;
			this.#isReloadDue = false;
			if (this.#host.reload()) this.#askLater();
			else this.recovered();
			return;
		}
		const kind = classifyPlaybackFailure(undefined, probe);
		if (kind === "network" || kind === "server") this.#readFailed(kind);
		else this.#stop(kind);
	}
}
