import { useEffect, useRef, useState } from "react";
import { type PlaybackFailure, probeStream } from "@/lib/playbackFailure";
import {
	ASK_SERVER_MS,
	PlaybackRecovery,
	type RecoveryHost,
} from "@/lib/playbackRecovery";
import { bufferedTo } from "@/lib/playbackStats";

/** The recovery of the player `video` belongs to, and whether to say that it is
 * under way. */
export function usePlaybackRecovery(player: {
	/** The stream playing, or about to. */
	url: string | null;
	video: HTMLVideoElement | null;
	reload: () => boolean;
	isHeld: () => boolean;
	stop: (failure: PlaybackFailure) => void;
}): { recovery: PlaybackRecovery; isReconnecting: boolean } {
	const [isReconnecting, setIsReconnecting] = useState(false);
	const latest = useRef(player);
	useEffect(() => {
		latest.current = player;
	});
	const [recovery] = useState(() => {
		const host: RecoveryHost = {
			nowMs: () => performance.now(),
			bufferedMs: () => {
				const { video } = latest.current;
				// One that failed has nothing left to show of what it held.
				if (!video || video.error) return 0;
				return (bufferedTo(video) - video.currentTime) * 1000;
			},
			ask: () =>
				probeStream(
					latest.current.url ?? "",
					AbortSignal.timeout(ASK_SERVER_MS),
				),
			onReconnecting: setIsReconnecting,
			reload: () => latest.current.reload(),
			isHeld: () => latest.current.isHeld(),
			stop: (failure) => latest.current.stop(failure),
		};
		return new PlaybackRecovery(host);
	});
	useEffect(() => {
		const online = () => recovery.networkReturned();
		window.addEventListener("online", online);
		return () => {
			window.removeEventListener("online", online);
			recovery.recovered();
		};
	}, [recovery]);
	return { recovery, isReconnecting };
}
