import { useCallback, useEffect, useRef, useState } from "react";
import {
	grantRenewalDelayMs,
	type MediaGrant,
	requestGrant,
} from "@/lib/receiver";

/** How soon to ask again for a grant to replace one that still works. */
const RETRY_MS = 60_000;

const errorName = (error: unknown) =>
	error instanceof DOMException ? error.name : "";

/** Whether this browser can hand a film to a television at all. */
export function canCast(): boolean {
	return "remote" in HTMLMediaElement.prototype;
}

export interface Casting {
	/** A device is playing the film. */
	isConnected: boolean;
	/** The film is ready to be handed over, and the browser wants another press
	 * before it shows its devices. */
	needsPress: boolean;
	/** The address the element plays while casting. It may still be the last
	 * file's, while this one's is asked for. */
	grant: MediaGrant | null;
	/** Why casting stopped, where it was not the viewer's doing. */
	problem: string | null;
	start: () => void;
	/** Show the browser's devices, to choose, change or leave one. */
	choose: () => void;
	stop: (problem?: string) => void;
}

/**
 * Casting through the browser's own device picker (the Remote Playback API:
 * Google Cast in Chromium, AirPlay in Safari).
 *
 * The receiver fetches whatever address the element has, without this
 * browser's cookie, so the element is given a media grant's before the picker
 * opens, and a fresh one before each expires. The element stays in charge:
 * position, seeking and progress work as they do for a film played here.
 *
 */
export function useCasting({
	video,
	isCasting,
	onCastingChange,
	fileId,
	onSwap,
}: {
	video: HTMLVideoElement | null;
	/** The viewer asked to cast, whether or not a device has been chosen. The
	 * caller's, as which version plays depends on it. */
	isCasting: boolean;
	onCastingChange: (isCasting: boolean) => void;
	/** The file to play, or null while that is not known. */
	fileId: string | null;
	/** Told just before the element's address changes, so playback can be put
	 * back where it was. */
	onSwap: () => void;
}): Casting {
	const [isConnected, setIsConnected] = useState(false);
	const [needsPress, setNeedsPress] = useState(false);
	const [grant, setGrant] = useState<MediaGrant | null>(null);
	const [problem, setProblem] = useState<string | null>(null);

	const swap = useRef(onSwap);
	useEffect(() => {
		swap.current = onSwap;
	});

	const isSwapped = grant !== null;
	const stop = useCallback(
		(problem?: string) => {
			if (isSwapped) swap.current();
			onCastingChange(false);
			setIsConnected(false);
			setNeedsPress(false);
			setGrant(null);
			setProblem(problem ?? null);
		},
		[isSwapped, onCastingChange],
	);

	useEffect(() => {
		if (!isCasting || fileId === null) return;
		let isCurrent = true;
		let timer: ReturnType<typeof setTimeout> | undefined;
		const held = grant?.fileId === fileId ? grant : null;
		const ask = async () => {
			try {
				const fresh = await requestGrant(fileId);
				if (!isCurrent) return;
				swap.current();
				setGrant(fresh);
			} catch (error) {
				if (!isCurrent) return;
				// The one in use goes on working until it expires.
				if (held && Date.now() < held.expiresAtMs) {
					timer = setTimeout(ask, RETRY_MS);
				} else {
					stop(error instanceof Error ? error.message : "Casting stopped");
				}
			}
		};
		if (held) {
			const delay = grantRenewalDelayMs(held.expiresAtMs, Date.now());
			timer = setTimeout(ask, delay);
		} else {
			void ask();
		}
		return () => {
			isCurrent = false;
			clearTimeout(timer);
		};
	}, [isCasting, fileId, grant, stop]);

	const choose = useCallback(async () => {
		if (!video) return;
		setNeedsPress(false);
		try {
			await video.remote.prompt();
		} catch (error) {
			// Closing the picker leaves a device that is playing alone.
			if (video.remote.state !== "disconnected") return;
			switch (errorName(error)) {
				case "NotAllowedError":
				case "AbortError":
					stop();
					break;
				case "NotFoundError":
					stop("No device to cast to was found.");
					break;
				default:
					stop("This browser can't cast this film.");
			}
		}
	}, [video, stop]);

	// The picker opens only for a file the element has begun to read, and only
	// soon after a press, which loading the file may outlast.
	const isReadyToChoose = isCasting && isSwapped && !isConnected;
	useEffect(() => {
		if (!video || !isReadyToChoose) return;
		const loaded = () => {
			if (navigator.userActivation?.isActive) void choose();
			else setNeedsPress(true);
		};
		video.addEventListener("loadedmetadata", loaded, { once: true });
		return () => video.removeEventListener("loadedmetadata", loaded);
	}, [video, isReadyToChoose, choose]);

	useEffect(() => {
		const remote = video && canCast() ? video.remote : null;
		if (!remote || !isCasting) return;
		const connected = () => setIsConnected(true);
		const disconnected = () => stop();
		remote.addEventListener("connect", connected);
		remote.addEventListener("disconnect", disconnected);
		return () => {
			remote.removeEventListener("connect", connected);
			remote.removeEventListener("disconnect", disconnected);
		};
	}, [video, isCasting, stop]);

	const start = useCallback(() => {
		setProblem(null);
		onCastingChange(true);
	}, [onCastingChange]);

	return {
		isConnected,
		needsPress,
		grant,
		problem,
		start,
		choose,
		stop,
	};
}
