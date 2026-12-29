import {
	useCallback,
	useEffect,
	useEffectEvent,
	useRef,
	useState,
	useSyncExternalStore,
} from "react";
import { toast } from "sonner";
import { z } from "zod";
import type { components } from "@/api.gen";
import { env } from "@/env";
import { apiClient } from "@/lib/apiClient";
import { ApiError, apiError } from "@/lib/problem";
import {
	type PartyState,
	type RoomPlayer,
	WatchParty,
	type WatchRoom,
} from "@/lib/watchTogether";

type JoinedWatchRoom = components["schemas"]["JoinedWatchRoom"];
export type WatchRoomSettings = components["schemas"]["WatchRoomSettings"];

/** How often the player is held against the room. */
const TICK_MS = 500;
/** How often the room's clock is read, and a report that did not arrive is made
 * again. */
const READ_CLOCK_MS = 10_000;
/** The first wait before asking for a lost place again; each further failure
 * doubles it, up to `MAX_RETRY_MS`: well within the half minute a place lasts
 * with no stream open. */
const FIRST_RETRY_MS = 1_000;
const MAX_RETRY_MS = 15_000;

/** `HTMLMediaElement.HAVE_*`. */
const HAVE_METADATA = 1;
const HAVE_FUTURE_DATA = 3;
const HAVE_ENOUGH_DATA = 4;
/** Enough to go on with after a stall, where the browser does not say so. */
const PLENTY_SECS = 5;
/** A pause this close to the end is the end. */
const END_MARGIN_SECS = 0.5;
/** How near to where it was asked to go a player lands: Vidstack keeps a tenth
 * of a second from either end. */
const LANDING_SECS = 0.15;

const watchRoomSchema = z.object({
	id: z.string(),
	title_id: z.string(),
	media_id: z.string(),
	revision: z.number(),
	settings: z.object({
		controls: z.enum(["everyone", "host"]),
		on_stall: z.enum(["wait", "carry_on"]),
	}),
	is_playing: z.boolean(),
	is_waiting: z.boolean(),
	position_secs: z.number(),
	as_of_ms: z.number(),
	clock_ms: z.number(),
	participants: z.array(
		z.object({
			id: z.string(),
			name: z.string(),
			is_host: z.boolean(),
			is_connected: z.boolean(),
			is_stalled: z.boolean(),
		}),
	),
}) satisfies z.ZodType<WatchRoom>;

function parseRoom(data: string): WatchRoom | null {
	try {
		return watchRoomSchema.parse(JSON.parse(data));
	} catch (err) {
		console.error("Ignored a malformed watch room", err);
		return null;
	}
}

// The place this tab has in a room, so that a reload takes it again.
const placeKey = (roomId: string) => `beam:watch-room:${roomId}`;

function readPlace(roomId: string): string | null {
	try {
		return sessionStorage.getItem(placeKey(roomId));
	} catch {
		return null;
	}
}

/** Remember the place `joined` names, for the page about to open its room. */
export function keepPlace({ room, participant_id }: JoinedWatchRoom): void {
	try {
		sessionStorage.setItem(placeKey(room.id), participant_id);
	} catch {
		// Storage is disabled: a reload asks to join again.
	}
}

function forgetPlace(roomId: string): void {
	try {
		sessionStorage.removeItem(placeKey(roomId));
	} catch {
		// Nothing was kept.
	}
}

/** Make a room for a movie or an episode, starting at `positionSecs`. */
export async function createWatchRoom(
	titleId: string,
	positionSecs: number,
): Promise<JoinedWatchRoom> {
	const { data, error } = await apiClient.POST("/v1/watch-rooms", {
		body: { title_id: titleId, position_secs: positionSecs },
	});
	if (error) throw apiError(error, "Could not start watching together");
	return data;
}

async function joinWatchRoom(id: string): Promise<JoinedWatchRoom> {
	const { data, error, response } = await apiClient.POST(
		"/v1/watch-rooms/{id}/participants",
		{
			params: { path: { id } },
			body: { participant_id: readPlace(id) },
		},
	);
	if (error) {
		const failure = apiError(error, "Could not join");
		throw new ApiError(failure.message, failure.code, response.status);
	}
	keepPlace(data);
	return data;
}

/** Where the viewer stands with a room. */
export type Membership =
	/** Invited, and not in it. */
	| { kind: "invited"; problem: string | null }
	| { kind: "joining" }
	| { kind: "joined"; party: WatchParty }
	/** There is no such room for this viewer: it has ended, or they may not see
	 * what it plays. The server does not say which. */
	| { kind: "gone" }
	/** The viewer was in it, and it has gone since, for either reason. The film
	 * goes on without the party. */
	| { kind: "ended"; party: WatchParty }
	| { kind: "left" };

/**
 * A place in the room `id`, taken by itself where this tab had one already and
 * by `join` otherwise.
 *
 * While it is held, the room's event stream is open, and what the server says
 * goes to the party. A stream the server refuses to open again means the place
 * may be lost, so it is asked for again; where there is no such room any more,
 * as after a restart, the player goes on alone. A tab that is closed or goes
 * elsewhere only stops listening: the server keeps its place for half a minute,
 * which is what a reload needs.
 */
export function useWatchRoom(id: string) {
	const [membership, setMembership] = useState<Membership>(() =>
		readPlace(id) ? { kind: "joining" } : { kind: "invited", problem: null },
	);
	const [isConnected, setIsConnected] = useState(true);
	const participantId = useRef("");

	/** Sends a request that is answered with the room, and reads its clock. */
	const readRoom = async (
		party: WatchParty,
		ask: () => Promise<{ data?: WatchRoom; error?: unknown }>,
		failure: string,
	): Promise<WatchRoom> => {
		const sentAt = performance.now();
		const { data, error } = await ask();
		if (!data) throw apiError(error, failure);
		party.clock.read(data.clock_ms, sentAt, performance.now());
		return data;
	};

	const report = async (party: WatchParty) => {
		try {
			const room = await readRoom(
				party,
				() =>
					apiClient.PUT("/v1/watch-rooms/{id}/participants/{participant_id}", {
						params: { path: { id, participant_id: participantId.current } },
						body: { is_stalled: party.isStalled },
					}),
				"The room could not be read",
			);
			party.receive(room);
		} catch {
			// Said again in a moment; a place that is lost ends the stream.
		}
	};

	const makeParty = (joined: JoinedWatchRoom): WatchParty => {
		const party: WatchParty = new WatchParty(
			joined.room,
			joined.participant_id,
			{
				setPlayback: (body) =>
					readRoom(
						party,
						() =>
							apiClient.PUT("/v1/watch-rooms/{id}/playback", {
								params: { path: { id } },
								body,
							}),
						"The others were not told",
					),
				reportStalled: () => void report(party),
				onRefused: (error) => {
					toast.error(
						error instanceof Error ? error.message : "The others were not told",
					);
				},
			},
			() => performance.now(),
		);
		return party;
	};

	const enter = async () => {
		const sentAt = performance.now();
		const joined = await joinWatchRoom(id);
		participantId.current = joined.participant_id;
		return { joined, sentAt, answeredAt: performance.now() };
	};

	const join = async () => {
		setMembership({ kind: "joining" });
		try {
			const { joined, sentAt, answeredAt } = await enter();
			const party = makeParty(joined);
			party.clock.read(joined.room.clock_ms, sentAt, answeredAt);
			setMembership({ kind: "joined", party });
		} catch (error) {
			if (error instanceof ApiError && error.status === 404) {
				forgetPlace(id);
				setMembership({ kind: "gone" });
				return;
			}
			setMembership({
				kind: "invited",
				problem: error instanceof Error ? error.message : "Could not join",
			});
		}
	};

	const hasResumed = useRef(false);
	const resume = useEffectEvent(() => {
		if (membership.kind !== "joining" || hasResumed.current) return;
		hasResumed.current = true;
		void join();
	});
	useEffect(() => resume(), []);

	const party = membership.kind === "joined" ? membership.party : null;
	const reportNow = useEffectEvent(report);
	/** Asks for the place again. Whether there is one to go on with. */
	const enterAgain = useEffectEvent(
		async (party: WatchParty, isCurrent: () => boolean) => {
			const { joined, sentAt, answeredAt } = await enter();
			if (!isCurrent()) return;
			party.clock.read(joined.room.clock_ms, sentAt, answeredAt);
			party.rejoined(joined.participant_id, joined.room);
		},
	);
	useEffect(() => {
		if (!party) return;
		let isCurrent = true;
		let source: EventSource;
		let retry: ReturnType<typeof setTimeout> | undefined;
		let retryMs = FIRST_RETRY_MS;

		const open = () => {
			source = new EventSource(
				`${env.C_STREAM_SERVER_URL}/v1/watch-rooms/${id}/participants/${participantId.current}/events`,
				{ withCredentials: true },
			);
			source.onopen = () => {
				retryMs = FIRST_RETRY_MS;
				setIsConnected(true);
				// The connection may have been lost to this computer sleeping.
				party.clock.startAgain();
				void reportNow(party);
			};
			source.onerror = () => {
				setIsConnected(false);
				if (source.readyState === EventSource.CLOSED) void takePlaceAgain();
			};
			source.onmessage = (message) => {
				const room = parseRoom(message.data);
				if (room) party.receive(room);
			};
		};
		const takePlaceAgain = async () => {
			try {
				await enterAgain(party, () => isCurrent);
				if (isCurrent) retry = setTimeout(open, retryMs);
			} catch (error) {
				if (!isCurrent) return;
				if (error instanceof ApiError && error.status === 404) {
					forgetPlace(id);
					party.end();
					setMembership({ kind: "ended", party });
					return;
				}
				retry = setTimeout(takePlaceAgain, retryMs);
			}
			retryMs = Math.min(retryMs * 2, MAX_RETRY_MS);
		};
		open();
		const ticks = setInterval(() => party.tick(), TICK_MS);
		const readings = setInterval(() => void reportNow(party), READ_CLOCK_MS);

		return () => {
			isCurrent = false;
			clearTimeout(retry);
			clearInterval(ticks);
			clearInterval(readings);
			source.close();
		};
	}, [party, id]);

	const leave = async () => {
		forgetPlace(id);
		setMembership({ kind: "left" });
		// Where this does not arrive, the place lapses by itself.
		await apiClient
			.DELETE("/v1/watch-rooms/{id}/participants/{participant_id}", {
				params: { path: { id, participant_id: participantId.current } },
			})
			.catch(() => undefined);
	};

	const setSettings = async (body: WatchRoomSettings) => {
		if (!party) return;
		try {
			const room = await readRoom(
				party,
				() =>
					apiClient.PUT("/v1/watch-rooms/{id}/settings", {
						params: { path: { id } },
						body,
					}),
				"The settings could not be changed",
			);
			party.receive(room);
		} catch (error) {
			toast.error(
				error instanceof Error
					? error.message
					: "The settings could not be changed",
			);
		}
	};

	return {
		membership,
		/** Whether the server's stream is open; it is being reopened if not. */
		isConnected,
		/** Which of the room's participants this viewer is. */
		isMe: (participant: { id: string }) =>
			participant.id === participantId.current,
		join,
		leave,
		setSettings,
	};
}

/** The room and this viewer's part in it, kept current. */
export function usePartyState(party: WatchParty): PartyState {
	return useSyncExternalStore(party.subscribe, party.state);
}

/** What the page knows of its player that the media element does not. */
export interface RoomPlayerHost {
	/** Where `video.currentTime` is in the title. */
	positionSecs(video: HTMLVideoElement): number;
	durationSecs(video: HTMLVideoElement): number | null;
	/** Where in the file on the element a moment of the title is; null in
	 * another. */
	fileSecs(secs: number): number | null;
	goTo(secs: number): void;
	/** It has a picture, and is not to play: nothing is waited for. */
	onHeld(): void;
	/** Playback failed, so there is nothing to wait for. */
	hasFailed: boolean;
}

function isHeld(video: HTMLVideoElement, secs: number): boolean {
	const { buffered } = video;
	for (let n = 0; n < buffered.length; n++) {
		if (buffered.start(n) <= secs && secs < buffered.end(n)) return true;
	}
	return false;
}

/**
 * Keeps `video` in step with `party`, and tells it what the viewer does.
 *
 * That is read off the element rather than the player's buttons, so a key, a
 * headset or the browser's own controls count too. What `goTo` and the page
 * themselves do to the element has to be told apart: `expectSeek` names where
 * the page is about to put it.
 */
export function useRoomPlayer(
	party: WatchParty | null,
	video: HTMLVideoElement | null,
	host: RoomPlayerHost,
): { expectSeek: (fileSecs: number | null) => void } {
	const latest = useRef(host);
	useEffect(() => {
		latest.current = host;
	});
	const expected = useRef<number | null>(null);

	useEffect(() => {
		if (!party || !video) return;
		const hasPicture = () =>
			latest.current.hasFailed ||
			video.ended ||
			video.readyState >= HAVE_FUTURE_DATA;
		const player: RoomPlayer = {
			isOpen: () =>
				!latest.current.hasFailed && video.readyState >= HAVE_METADATA,
			positionSecs: () => latest.current.positionSecs(video),
			durationSecs: () => latest.current.durationSecs(video),
			isPaused: () => video.paused,
			isSeeking: () => video.seeking,
			hasEnded: () => video.ended,
			hasPicture,
			hasPlenty: () =>
				latest.current.hasFailed ||
				video.ended ||
				video.readyState >= HAVE_ENOUGH_DATA ||
				isHeld(video, video.currentTime + PLENTY_SECS),
			isBuffered: (secs) => {
				const at = latest.current.fileSecs(secs);
				return at !== null && isHeld(video, at);
			},
			play: () => video.play(),
			pause: () => video.pause(),
			goTo: (secs) => latest.current.goTo(secs),
			setRate: (rate) => {
				if (video.playbackRate !== rate) video.playbackRate = rate;
			},
		};
		party.attach(player);

		// An event comes a moment after what it tells of, which may have been
		// undone since.
		const onPlay = () => {
			if (!video.paused) party.played();
		};
		const onPause = () => {
			const isAtEnd = video.currentTime >= video.duration - END_MARGIN_SECS;
			if (video.paused && !video.ended && !isAtEnd) party.paused();
		};
		const onSeeking = () => {
			const at = expected.current;
			if (at === null || Math.abs(video.currentTime - at) > LANDING_SECS) {
				party.sought(latest.current.positionSecs(video));
			}
		};
		const onSeeked = () => {
			if (!video.seeking) expected.current = null;
			party.tick();
		};
		const onChange = () => party.tick();
		const onCanPlay = () => {
			party.tick();
			if (video.paused) latest.current.onHeld();
		};
		const events = [
			["play", onPlay],
			["pause", onPause],
			["seeking", onSeeking],
			["seeked", onSeeked],
			["loadedmetadata", onChange],
			["canplay", onCanPlay],
			["canplaythrough", onChange],
			["ratechange", onChange],
		] as const;
		for (const [name, listener] of events) {
			video.addEventListener(name, listener);
		}
		return () => {
			for (const [name, listener] of events) {
				video.removeEventListener(name, listener);
			}
			party.detach(player);
		};
	}, [party, video]);

	const expectSeek = useCallback((fileSecs: number | null) => {
		expected.current = fileSecs;
	}, []);
	return { expectSeek };
}
