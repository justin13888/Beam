/**
 * Keeping one player in step with a room (ADR-0028).
 *
 * The room says where the film should be; `WatchParty` gets this browser's
 * player there, and turns what the viewer does to the player into what the
 * room is asked for. It knows neither React nor the media element, so that its
 * rules can be tested against a player that is a few plain fields.
 *
 * Positions are seconds from the start of the title, across the parts of a
 * version that has several: what every version has in common.
 */
import type { components } from "@/api.gen";

export type WatchRoom = components["schemas"]["WatchRoom"];
export type WatchPlayback = components["schemas"]["WatchPlaybackRequest"];

/** How far apart two viewers in step may be. */
export const AGREED_DISTANCE_SECS = 1;

/** This close is left alone. */
const CLOSE_SECS = 0.25;
/** A speed correction goes on until it is this close, not merely `CLOSE_SECS`:
 * it would start again a moment later. */
const EXACT_SECS = 0.05;
const CATCH_UP_RATE = 1.05;
const FALL_BACK_RATE = 0.95;

/** The film has nothing to show for this long before anyone is told. */
const STALLED_AFTER_MS = 750;
/** A seek that has not landed by now is made again. */
const SEEK_PATIENCE_MS = 30_000;
/** The room has moved this far from where a seek under way is to land. */
const SEEK_OUTDATED_SECS = 3;
/** The furthest ahead a seek aims, however long the last one took. */
const MAX_LEAD_SECS = 15;
/** A player this close to the end has nothing left to keep in step. */
const END_MARGIN_SECS = 0.5;
/** A seek shorter than this is the player's own doing: the shortest a viewer
 * makes with a key is five seconds. */
const LEAST_SEEK_SECS = 1;

/** How many readings of the room's clock count. Two clocks drift apart, so an
 * old reading loses its worth however quick it was. */
const CLOCK_READINGS = 12;

/** What the room's clock says, worked out from the answers that carried it. */
export class RoomClock {
	#readings: { offsetMs: number; roundTripMs: number }[] = [];
	#isOutdated = false;

	/** The room's clock said `clockMs` in the answer to a request sent and
	 * answered at these times on this browser's own. */
	read(clockMs: number, sentAtMs: number, answeredAtMs: number): void {
		if (this.#isOutdated) this.#readings = [];
		this.#isOutdated = false;
		const roundTripMs = answeredAtMs - sentAtMs;
		const offsetMs = clockMs + roundTripMs / 2 - answeredAtMs;
		this.#readings.push({ offsetMs, roundTripMs });
		if (this.#readings.length > CLOCK_READINGS) this.#readings.shift();
	}

	/** Let the next reading replace all the others: this browser may have slept
	 * since, and its own clock stood still. */
	startAgain(): void {
		this.#isOutdated = true;
	}

	/** The room's clock at `nowMs`; null before the first reading. */
	at(nowMs: number): number | null {
		let best: { offsetMs: number; roundTripMs: number } | null = null;
		for (const reading of this.#readings) {
			if (!best || reading.roundTripMs < best.roundTripMs) best = reading;
		}
		return best && nowMs + best.offsetMs;
	}
}

/** The player to keep in step. */
export interface RoomPlayer {
	/** Whether it knows its film: before that it can neither play nor seek. */
	isOpen(): boolean;
	positionSecs(): number;
	/** Null where it is not known. */
	durationSecs(): number | null;
	isPaused(): boolean;
	isSeeking(): boolean;
	hasEnded(): boolean;
	/** Whether it has the next moment to show. True for one that failed: nobody
	 * is to wait for it. */
	hasPicture(): boolean;
	/** Whether it has enough to go on for a while. */
	hasPlenty(): boolean;
	isBuffered(secs: number): boolean;
	play(): Promise<void>;
	pause(): void;
	goTo(secs: number): void;
	setRate(rate: number): void;
}

/** Why this player is not following: the viewer paused it alone, or the
 * browser wants them to press play first. */
export type Absence = "paused" | "blocked";

export interface PartyState {
	room: WatchRoom;
	absence: Absence | null;
}

/** What a party asks of the server. */
export interface PartyServer {
	setPlayback(playback: WatchPlayback): Promise<WatchRoom>;
	/** The viewer's film stopped to load, or goes on. */
	reportStalled(isStalled: boolean): void;
	/** The room was not changed. The player goes back to following it. */
	onRefused(error: unknown): void;
}

interface Target {
	isPlaying: boolean;
	/** Playing, and not held for somebody. */
	isMoving: boolean;
	secs: number;
}

export class WatchParty {
	readonly clock = new RoomClock();
	#state: PartyState;
	#player: RoomPlayer | null = null;
	/** What the viewer asked for and the server has not answered yet. */
	#asked: (WatchPlayback & { atMs: number }) | null = null;
	#isAsking = false;
	#seek: { startedAtMs: number; roomSecs: number; toSecs: number } | null =
		null;
	#lastSeekSecs = 0;
	#isCorrecting = false;
	/** Where the player was last seen. */
	#seenSecs = 0;
	#hasBeenInStep = false;
	#starvedSinceMs: number | null = null;
	#isStalled = false;
	readonly #listeners = new Set<() => void>();

	constructor(
		room: WatchRoom,
		private participantId: string,
		private readonly server: PartyServer,
		private readonly nowMs: () => number,
	) {
		this.#state = { room, absence: null };
	}

	subscribe = (listener: () => void): (() => void) => {
		this.#listeners.add(listener);
		return () => {
			this.#listeners.delete(listener);
		};
	};

	state = (): PartyState => this.#state;

	get isStalled(): boolean {
		return this.#isStalled;
	}

	/** Whether the viewer may play, pause and seek for everyone. */
	get canControl(): boolean {
		const { settings, participants } = this.#state.room;
		return (
			settings.controls === "everyone" ||
			participants.some(
				({ id, is_host }) => id === this.participantId && is_host,
			)
		);
	}

	/** Whether this player is to play, now or once the room holds it for nobody
	 * any more. */
	get wantsPlay(): boolean {
		return this.#state.absence === null && this.#target().isPlaying;
	}

	/** Whether the room holds this player for somebody. Not so for a pause of
	 * the viewer's own, even before the party is told of it. */
	get isHeld(): boolean {
		return this.wantsPlay && !this.#target().isMoving;
	}

	/** Where the film should be now. */
	positionSecs(): number {
		return this.#target().secs;
	}

	/** The room as the server last told it. An older one is ignored. */
	receive(room: WatchRoom): void {
		if (room.revision < this.#state.room.revision) return;
		this.#set({ room });
		this.tick();
	}

	/** The viewer has a place in the room again, which may be another one. */
	rejoined(participantId: string, room: WatchRoom): void {
		this.participantId = participantId;
		this.#set({ room });
		if (this.#isStalled) this.server.reportStalled(true);
		this.tick();
	}

	attach(player: RoomPlayer): void {
		this.#player = player;
		this.#seek = null;
		this.#seenSecs = player.positionSecs();
		this.tick();
	}

	detach(player: RoomPlayer): void {
		if (this.#player !== player) return;
		this.#player = null;
	}

	/** There is no room any more. The player goes on by itself, at its own
	 * speed, and is held for nobody. */
	end(): void {
		const player = this.#player;
		if (!player) return;
		this.#player = null;
		player.setRate(1);
		const isFollowing = this.#state.absence === null && !player.hasEnded();
		if (isFollowing && this.#target().isPlaying && player.isPaused()) {
			this.#play(player);
		}
	}

	/** Brings the player to where the room is. Called twice a second, and
	 * whenever either of them changes. */
	tick(): void {
		const player = this.#player;
		if (!player) return;
		const target = this.#target();
		this.#judgeStall(player);
		if (!player.isOpen()) return;
		this.#follow(player, target);
		this.#seenSecs = player.positionSecs();
	}

	/** The player began to play. */
	played(): void {
		const target = this.#target();
		if (this.#state.absence !== null) {
			this.#set({ absence: null });
			this.#seek = null;
		}
		if (!target.isPlaying && this.canControl) this.#ask(true, target.secs);
		else this.tick();
	}

	/** The player was paused, short of its end. */
	paused(): void {
		const player = this.#player;
		if (!player || this.#state.absence !== null) return;
		if (!this.#target().isMoving) return;
		if (this.canControl) this.#ask(false, player.positionSecs());
		else this.#set({ absence: "paused" });
	}

	/** The player was sent to `secs`, and not by this. */
	sought(secs: number): void {
		if (this.#state.absence !== null && !this.canControl) return;
		if (Math.abs(secs - this.#seenSecs) < LEAST_SEEK_SECS) return;
		this.#seenSecs = secs;
		// The seek is under way already, and is no measure of what one costs.
		this.#seek = null;
		if (this.canControl) this.#ask(this.#target().isPlaying, secs);
		else this.tick();
	}

	/** Move the film for everyone, this player included. */
	seekTo(secs: number): void {
		if (!this.canControl) return;
		this.#ask(this.#target().isPlaying, secs);
	}

	#set(changes: Partial<PartyState>): void {
		this.#state = { ...this.#state, ...changes };
		for (const listener of this.#listeners) listener();
	}

	#target(): Target {
		const now = this.nowMs();
		const { room } = this.#state;
		const isPlaying = this.#asked?.is_playing ?? room.is_playing;
		const isMoving = isPlaying && !(room.is_playing && room.is_waiting);
		if (this.#asked) {
			const { position_secs, atMs } = this.#asked;
			const elapsedMs = isMoving ? now - atMs : 0;
			return { isPlaying, isMoving, secs: position_secs + elapsedMs / 1000 };
		}
		const clockMs = this.clock.at(now) ?? room.clock_ms;
		const elapsedMs = isMoving ? Math.max(0, clockMs - room.as_of_ms) : 0;
		return { isPlaying, isMoving, secs: room.position_secs + elapsedMs / 1000 };
	}

	#ask(isPlaying: boolean, positionSecs: number): void {
		this.#asked = {
			is_playing: isPlaying,
			position_secs: Math.max(0, positionSecs),
			atMs: this.nowMs(),
		};
		if (!this.#isAsking) void this.#deliver();
		this.tick();
	}

	/** Sends what was asked for last, one request at a time: what was
	 * overtaken while another was under way is never sent. */
	async #deliver(): Promise<void> {
		this.#isAsking = true;
		let sent: WatchPlayback | null = null;
		while (this.#asked !== sent) {
			sent = this.#asked;
			const { isPlaying, secs } = this.#target();
			try {
				const room = await this.server.setPlayback({
					is_playing: isPlaying,
					position_secs: secs,
				});
				if (room.revision >= this.#state.room.revision) this.#set({ room });
			} catch (error) {
				if (this.#asked === sent) this.server.onRefused(error);
			}
		}
		this.#asked = null;
		this.#isAsking = false;
		this.tick();
	}

	#follow(player: RoomPlayer, target: Target): void {
		if (this.#state.absence !== null) {
			player.setRate(1);
			return;
		}
		const durationSecs = player.durationSecs();
		const secs = Math.min(
			target.secs,
			durationSecs ?? Number.POSITIVE_INFINITY,
		);
		const isOver =
			durationSecs !== null && secs >= durationSecs - END_MARGIN_SECS;
		// To play a film that has ended is to start it again.
		if (player.hasEnded()) {
			if (!isOver) this.#goTo(player, secs, target.isMoving);
			return;
		}
		if (target.isMoving && player.isPaused()) this.#play(player);
		if (!target.isMoving && !player.isPaused()) player.pause();
		if (this.#isSeekUnderWay(player, secs, target.isMoving)) return;

		const behindSecs = secs - player.positionSecs();
		const distance = Math.abs(behindSecs);
		if (player.hasPicture() && distance <= AGREED_DISTANCE_SECS) {
			this.#hasBeenInStep = true;
		}
		// Held for somebody, everyone is a little off, whoever is loading most of
		// all: to seek now would have them load again.
		const isHeld = target.isPlaying && !target.isMoving;
		const furthest = target.isMoving
			? AGREED_DISTANCE_SECS
			: isHeld
				? SEEK_OUTDATED_SECS
				: CLOSE_SECS;
		if (distance > furthest) {
			this.#goTo(player, secs, target.isMoving);
			return;
		}
		this.#isCorrecting =
			target.isMoving &&
			distance > (this.#isCorrecting ? EXACT_SECS : CLOSE_SECS);
		if (!this.#isCorrecting) player.setRate(1);
		else player.setRate(behindSecs > 0 ? CATCH_UP_RATE : FALL_BACK_RATE);
	}

	/** Whether a seek has yet to land, and where it is to is still right. */
	#isSeekUnderWay(
		player: RoomPlayer,
		secs: number,
		isMoving: boolean,
	): boolean {
		const seek = this.#seek;
		if (!seek) return false;
		const tookSecs = (this.nowMs() - seek.startedAtMs) / 1000;
		const hasLanded =
			!player.isSeeking() &&
			player.hasPicture() &&
			Math.abs(player.positionSecs() - seek.toSecs) <=
				AGREED_DISTANCE_SECS + tookSecs;
		if (hasLanded) {
			this.#lastSeekSecs = tookSecs;
			this.#seek = null;
			return false;
		}
		const expected = seek.roomSecs + (isMoving ? tookSecs : 0);
		if (
			tookSecs * 1000 > SEEK_PATIENCE_MS ||
			Math.abs(secs - expected) > SEEK_OUTDATED_SECS
		) {
			this.#seek = null;
			return false;
		}
		return true;
	}

	#goTo(player: RoomPlayer, secs: number, isMoving: boolean): void {
		// Where the others wait for this one, there is nobody to catch up with.
		const goesOnWithout =
			!this.#hasBeenInStep || this.#state.room.settings.on_stall === "carry_on";
		const leadSecs =
			isMoving && goesOnWithout && !player.isBuffered(secs)
				? Math.min(this.#lastSeekSecs, MAX_LEAD_SECS)
				: 0;
		const toSecs = Math.min(
			secs + leadSecs,
			player.durationSecs() ?? Number.POSITIVE_INFINITY,
		);
		this.#seek = { startedAtMs: this.nowMs(), roomSecs: secs, toSecs };
		this.#isCorrecting = false;
		player.setRate(1);
		player.goTo(toSecs);
	}

	#play(player: RoomPlayer): void {
		player.play().catch((error: unknown) => {
			// Anything else is the player's own to report, and a new source
			// interrupts a play for no fault of anyone's.
			const isBlocked =
				error instanceof DOMException && error.name === "NotAllowedError";
			if (isBlocked && this.#player === player) {
				this.#set({ absence: "blocked" });
			}
		});
	}

	#judgeStall(player: RoomPlayer): void {
		const now = this.nowMs();
		if (player.hasPicture()) this.#starvedSinceMs = null;
		else this.#starvedSinceMs ??= now;
		const isStarved =
			this.#starvedSinceMs !== null &&
			now - this.#starvedSinceMs >= STALLED_AFTER_MS;
		// Somebody who has only just come, or is watching alone, holds nobody up.
		const isAwaited = this.#hasBeenInStep && this.#state.absence === null;
		const isStalled =
			isAwaited && (this.#isStalled ? !player.hasPlenty() : isStarved);
		if (isStalled === this.#isStalled) return;
		this.#isStalled = isStalled;
		this.server.reportStalled(isStalled);
	}
}
