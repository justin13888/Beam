import { canPlayHLSNatively } from "@vidstack/react";
import { useEffect, useState } from "react";
import type { NativeCaption } from "@/lib/startTracks";

const NONE: readonly NativeCaption[] = [];

/**
 * The subtitles inside the file playing that the browser hands the player
 * itself, as WebKit does an MP4's timed text, and so are in its captions menu.
 *
 * Vidstack adds them only where the browser plays HLS natively. They are read
 * from the element and not from Vidstack's list, which keeps those of the file
 * before when another is loaded into the same element.
 */
export function useNativeCaptions(
	video: HTMLVideoElement | null,
): readonly NativeCaption[] {
	const [captions, setCaptions] = useState(NONE);
	useEffect(() => {
		if (!video || !canPlayHLSNatively(video)) return;
		const tracks = video.textTracks;
		const read = () => {
			// The player's own tracks are `<track>` elements.
			const own = new Set(
				Array.from(video.querySelectorAll("track"), ({ track }) => track),
			);
			const found = Array.from(tracks).filter(
				(track) =>
					(track.kind === "subtitles" || track.kind === "captions") &&
					!own.has(track),
			);
			setCaptions(found.length > 0 ? found : NONE);
		};
		read();
		tracks.addEventListener("addtrack", read);
		tracks.addEventListener("removetrack", read);
		// Loading another file drops this one's tracks without `removetrack`.
		video.addEventListener("emptied", read);
		return () => {
			tracks.removeEventListener("addtrack", read);
			tracks.removeEventListener("removetrack", read);
			video.removeEventListener("emptied", read);
			setCaptions(NONE);
		};
	}, [video]);
	return captions;
}
