/**
 * Why playback failed, in words a viewer can act on.
 *
 * The browser counterpart of the Android player's `PlaybackFailures.kt`. A
 * media element says less than ExoPlayer does: a lost connection, a refused
 * session, a file that is gone and one it cannot decode can all arrive as
 * `MEDIA_ERR_SRC_NOT_SUPPORTED`. So the stream itself is asked first, and the
 * element's own code is believed only once the server is known to serve the
 * file.
 */
import { apiClient } from "@/lib/apiClient";

export type PlaybackFailureKind =
	| "network"
	| "session"
	| "missing"
	| "stopped"
	| "unsupported"
	| "server"
	| "unknown";

export interface PlaybackFailure {
	kind: PlaybackFailureKind;
	message: string;
	/** Whether the same request may well succeed. */
	canRetry: boolean;
	/** Whether another version of the title is worth trying. */
	suggestsAnotherVersion: boolean;
}

const FAILURES: Record<PlaybackFailureKind, Omit<PlaybackFailure, "kind">> = {
	network: {
		message: "Lost the connection to the server.",
		canRetry: true,
		suggestsAnotherVersion: false,
	},
	// Asking about the session has already told the app that it ended, which
	// takes the viewer to sign in and back.
	session: {
		message: "Your session expired. Sign in again to continue.",
		canRetry: false,
		suggestsAnotherVersion: false,
	},
	missing: {
		message: "This file is no longer available to you.",
		canRetry: false,
		suggestsAnotherVersion: true,
	},
	// Offering another version would only invite the viewer around the stop.
	stopped: {
		message: "An administrator stopped this stream.",
		canRetry: false,
		suggestsAnotherVersion: false,
	},
	unsupported: {
		message: "This browser cannot play this file.",
		canRetry: false,
		suggestsAnotherVersion: true,
	},
	server: {
		message: "The server could not send this file.",
		canRetry: true,
		suggestsAnotherVersion: true,
	},
	unknown: {
		message: "Playback stopped unexpectedly.",
		canRetry: true,
		suggestsAnotherVersion: true,
	},
};

export function playbackFailure(kind: PlaybackFailureKind): PlaybackFailure {
	return { kind, ...FAILURES[kind] };
}

/** `MediaError`'s codes, which jsdom does not define. */
const MEDIA_ERR_NETWORK = 2;
const MEDIA_ERR_DECODE = 3;
export const MEDIA_ERR_SRC_NOT_SUPPORTED = 4;

/** What the server said about the stream when asked: its status, or
 * `unreachable`; and for a 401, whether the session itself is still good. */
export interface StreamProbe {
	status: number | "unreachable";
	sessionHonoured: boolean;
}

/** Judge a failure from the media element's error code and the stream's own
 * answer. */
export function classifyPlaybackFailure(
	mediaErrorCode: number | undefined,
	probe: StreamProbe,
): PlaybackFailureKind {
	const { status, sessionHonoured } = probe;
	if (status === "unreachable") return "network";
	// A 401 while the session is good came from something in front of the
	// server, which a retry may get past.
	if (status === 401) return sessionHonoured ? "server" : "session";
	if (status === 403 || status === 404) return "missing";
	// `stream-stopped` is the only 409 a stream answers with, and a `HEAD` has
	// no body to say so.
	if (status === 409) return "stopped";
	if (status >= 400) return "server";
	switch (mediaErrorCode) {
		case MEDIA_ERR_NETWORK:
			return "network";
		case MEDIA_ERR_DECODE:
		case MEDIA_ERR_SRC_NOT_SUPPORTED:
			return "unsupported";
		default:
			return "unknown";
	}
}

/** Ask the server about a stream the player could not play. */
export async function probeStream(
	url: string,
	signal?: AbortSignal,
): Promise<StreamProbe> {
	try {
		const { status } = await fetch(url, {
			method: "HEAD",
			credentials: "include",
			cache: "no-store",
			signal,
		});
		if (status !== 401) return { status, sessionHonoured: true };
		const me = await apiClient.GET("/v1/me", { credentials: "include" });
		return { status, sessionHonoured: me.response.ok };
	} catch {
		return { status: "unreachable", sessionHonoured: true };
	}
}

/** What went wrong with `url`, which failed with `mediaErrorCode`. */
export async function diagnosePlaybackFailure(
	url: string,
	mediaErrorCode: number | undefined,
): Promise<PlaybackFailure> {
	return playbackFailure(
		classifyPlaybackFailure(mediaErrorCode, await probeStream(url)),
	);
}
