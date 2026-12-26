import { useCallback, useEffect, useRef } from "react";
import { BEFORE_SIGN_OUT_EVENT } from "@/hooks/auth";
import type { ProgressSample } from "@/lib/progressQueue";
import { progressReporterFor } from "@/lib/progressReporter";

/** Minimum playback-position delta (seconds) between two progress beacons
 * for the same file, so a `timeupdate` firing several times a second doesn't
 * turn into a PUT request several times a second. */
const REPORT_INTERVAL_SECS = 15;

/**
 * Decides which of the player's positions are worth reporting for `userId`,
 * and hands them to that user's `ProgressReporter`, which sends and retries
 * them.
 *
 * `report` throttles to one every `REPORT_INTERVAL_SECS` of playback per file
 * (FR-507); `force` bypasses that for a pause, a seek and the end, where
 * losing the last few seconds would be visible. Whatever was last offered is
 * also sent when the page is hidden or left, when the component goes, and as
 * a sign-out begins.
 */
export function usePlaybackBeacon(userId: string | null) {
	/** The newest position offered, whether or not it was due. */
	const latest = useRef<ProgressSample | null>(null);
	const lastSent = useRef<ProgressSample | null>(null);

	const send = useCallback(
		(sample: ProgressSample, keepalive: boolean) => {
			lastSent.current = sample;
			progressReporterFor(userId)?.report(sample, { keepalive });
		},
		[userId],
	);

	const report = useCallback(
		(sample: ProgressSample, force = false) => {
			latest.current = sample;
			const last = lastSent.current;
			const moved =
				last?.fileId === sample.fileId
					? Math.abs(sample.positionSecs - last.positionSecs)
					: Number.POSITIVE_INFINITY;
			if (moved >= REPORT_INTERVAL_SECS || (force && moved > 0)) {
				send(sample, false);
			}
		},
		[send],
	);

	/** Send the newest position, unless it already went. */
	const flush = useCallback(
		({ keepalive = false } = {}) => {
			const sample = latest.current;
			const last = lastSent.current;
			if (!sample) return;
			const isSent =
				last?.fileId === sample.fileId &&
				last.positionSecs === sample.positionSecs;
			if (!isSent) send(sample, keepalive);
		},
		[send],
	);

	/** Forget the newest position: it is not where the viewer is any more. */
	const discard = useCallback(() => {
		latest.current = null;
	}, []);

	useEffect(() => {
		const leaving = () => flush({ keepalive: true });
		const hidden = () => {
			if (document.visibilityState === "hidden") leaving();
		};
		const signingOut = () => flush();
		window.addEventListener("pagehide", leaving);
		document.addEventListener("visibilitychange", hidden);
		window.addEventListener(BEFORE_SIGN_OUT_EVENT, signingOut);
		return () => {
			window.removeEventListener("pagehide", leaving);
			document.removeEventListener("visibilitychange", hidden);
			window.removeEventListener(BEFORE_SIGN_OUT_EVENT, signingOut);
			flush();
		};
	}, [flush]);

	return { report, flush, discard };
}
