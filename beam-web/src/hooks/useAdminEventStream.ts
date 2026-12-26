import {
	type QueryClient,
	type QueryKey,
	useQuery,
	useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useEffectEvent, useMemo, useRef, useState } from "react";
import { z } from "zod";
import type { components } from "@/api.gen";
import { env } from "@/env";
import { apiClient } from "@/lib/apiClient";
import { isUnderWay, readLatestScan, SILENT_SCAN_MS } from "@/lib/libraryScan";
import { ApiError, apiError } from "@/lib/problem";

export type AdminEvent = components["schemas"]["AdminEvent"];

/** How many events of one category the feed keeps. Per category, so a sweep
 * that reports every title cannot push the scans and system events out. */
const MAX_PER_CATEGORY = 100;

/** The first wait before reopening a stream the browser gave up on; each
 * further failure doubles it, up to `MAX_RETRY_MS`. */
const FIRST_RETRY_MS = 1_000;
const MAX_RETRY_MS = 30_000;

const HISTORY_KEY = ["admin", "events"] as const;

const count = z.number();

/** The parts of an event the app reads. A message that is not one is dropped
 * where it arrives, rather than breaking whichever component renders it. */
const adminEventSchema = z.object({
	id: z.string(),
	occurred_at: z.string().refine((at) => !Number.isNaN(Date.parse(at))),
	level: z.enum(["info", "warning", "error"]),
	category: z.enum(["library_scan", "scan_progress", "enrichment", "system"]),
	message: z.string(),
	library_id: z.string().nullish(),
	library_name: z.string().nullish(),
	scan: z
		.object({
			job_id: z.string(),
			phase: z.enum(["started", "progress", "completed", "failed"]),
			progress: z.object({
				total_count: count.nullish(),
				processed_count: count,
				added_count: count,
				changed_count: count,
				unchanged_count: count,
				deferred_count: count,
				failed_count: count,
				marked_missing_count: count,
				restored_count: count,
				relinked_count: count,
				purged_count: count,
			}),
		})
		.nullish(),
	enrichment: z
		.object({
			media_id: z.string(),
			kind: z.enum(["movie", "show"]),
			title: z.string().nullish(),
			status: z.enum(["pending", "enriched", "unmatched", "failed"]),
			matched_ref: z.string().nullish(),
			error: z.string().nullish(),
		})
		.nullish(),
}) satisfies z.ZodType<AdminEvent>;

function parseAdminEvent(data: string): AdminEvent | null {
	try {
		return adminEventSchema.parse(JSON.parse(data));
	} catch (err) {
		console.error("Ignored a malformed admin event", err);
		return null;
	}
}

/**
 * Holds `GET /v1/admin/events/stream` (SSE) open while `enabled`, which should
 * be gated on the caller being an administrator.
 *
 * `onOpen` runs each time the stream opens, the first time included. The
 * server does not replay what was sent while it was closed, so that is when to
 * read current state again.
 *
 * A browser reopens a stream that drops, but gives up for good on one that is
 * answered with anything but a 200 -- a proxy's 502 while the server restarts,
 * say. That one is reopened here. The browser does not say what the answer was,
 * and it may have been that the session ended, so the server is asked: a 401
 * ends the session as any other does (`onSessionRefused`).
 */
export function useAdminEvents({
	enabled,
	onEvent,
	onOpen,
}: {
	enabled: boolean;
	onEvent: (event: AdminEvent) => void;
	onOpen?: () => void;
}): { connected: boolean } {
	const [connected, setConnected] = useState(false);
	const handleEvent = useEffectEvent(onEvent);
	const handleOpen = useEffectEvent(() => onOpen?.());

	useEffect(() => {
		if (!enabled) return;

		let source: EventSource;
		let retry: ReturnType<typeof setTimeout> | undefined;
		let retryMs = FIRST_RETRY_MS;

		const open = () => {
			source = new EventSource(
				`${env.C_STREAM_SERVER_URL}/v1/admin/events/stream`,
				{ withCredentials: true },
			);
			source.onopen = () => {
				retryMs = FIRST_RETRY_MS;
				setConnected(true);
				handleOpen();
			};
			source.onerror = () => {
				setConnected(false);
				if (source.readyState !== EventSource.CLOSED) return;
				// Only a 401 matters, and `apiClient` reports it. A server that
				// cannot answer is the retry's to wait for.
				apiClient.GET("/v1/me", { credentials: "include" }).catch(() => {});
				retry = setTimeout(open, retryMs);
				retryMs = Math.min(retryMs * 2, MAX_RETRY_MS);
			};
			source.onmessage = (message) => {
				const event = parseAdminEvent(message.data);
				if (event) handleEvent(event);
			};
		};
		open();

		return () => {
			clearTimeout(retry);
			source.close();
			setConnected(false);
		};
	}, [enabled]);

	return { connected };
}

/**
 * Read a query again from now, abandoning a read already in flight: that one
 * may have been answered before the stream opened, and `invalidateQueries`
 * alone would settle for it when it is the query's first.
 */
export async function readAgain(client: QueryClient, queryKey: QueryKey) {
	await client.cancelQueries({ queryKey });
	await client.invalidateQueries({ queryKey });
}

/**
 * One feed out of any number of events, newest first: each event once, a
 * running scan as its latest report alone, and at most `MAX_PER_CATEGORY` of
 * any category.
 */
function toFeed(events: AdminEvent[]): AdminEvent[] {
	const seen = new Set<string>();
	const kept = new Map<string, number>();
	return [...events]
		.sort((a, b) => Date.parse(b.occurred_at) - Date.parse(a.occurred_at))
		.filter(({ id, scan, category }) => {
			const key = scan ? `scan ${scan.job_id}` : id;
			const ofCategory = kept.get(category) ?? 0;
			if (seen.has(key) || ofCategory >= MAX_PER_CATEGORY) return false;
			seen.add(key);
			kept.set(category, ofCategory + 1);
			return true;
		});
}

function reportsRunningScan({ scan }: AdminEvent): boolean {
	return scan?.phase === "started" || scan?.phase === "progress";
}

/** Whether the scan `event` reports on is over, as far as can be told: a read
 * that fails is no evidence of it. */
async function scanIsOver({ scan, library_id }: AdminEvent): Promise<boolean> {
	if (!scan || !library_id) return false;
	try {
		const latest = await readLatestScan(library_id);
		return latest?.id !== scan.job_id || !isUnderWay(latest);
	} catch (err) {
		// The library itself is gone.
		return err instanceof ApiError && err.status === 404;
	}
}

/**
 * The admin event feed (FR-604): the history the server keeps, and live events
 * on top of it as they happen. The history is read again whenever the stream
 * opens, so a gap in the stream leaves none in what the server kept.
 *
 * The history never holds a scan's reports, so a scan last seen running has its
 * job read when the stream opens, and whenever it falls silent. Its row goes
 * once the scan is over.
 */
export function useAdminEventStream(enabled: boolean) {
	const queryClient = useQueryClient();
	const [live, setLive] = useState<AdminEvent[]>([]);

	const { data: history, error } = useQuery({
		queryKey: HISTORY_KEY,
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/events", {
				params: { query: { first: MAX_PER_CATEGORY } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load recent events");
			// Oldest first on the wire.
			return [...data.items].reverse();
		},
		enabled,
	});

	/** Read the job of each scan `running` reports on, and drop the rows of
	 * those that are over. */
	const dropFinishedScans = async (running: AdminEvent[]) => {
		const over = await Promise.all(running.map(scanIsOver));
		const finished = new Set(
			running.filter((_, n) => over[n]).map(({ scan }) => scan?.job_id),
		);
		if (finished.size === 0) return;
		// An end reported during the read stays.
		setLive((prev) =>
			prev.filter(
				(event) =>
					!(reportsRunningScan(event) && finished.has(event.scan?.job_id)),
			),
		);
	};

	const { connected } = useAdminEvents({
		enabled,
		onEvent: (event) => setLive((prev) => toFeed([event, ...prev])),
		onOpen: () => {
			readAgain(queryClient, HISTORY_KEY);
			dropFinishedScans(live.filter(reportsRunningScan));
		},
	});

	// One wait per running scan, by the id of its latest report: a new report
	// restarts its own scan's wait and leaves every other scan's running.
	const silentWaits = useRef(new Map<string, ReturnType<typeof setInterval>>());
	const checkSilentScan = useEffectEvent((report: AdminEvent) =>
		dropFinishedScans([report]),
	);
	useEffect(() => {
		const waits = silentWaits.current;
		const reports = live.filter(reportsRunningScan);
		const latest = new Set(reports.map(({ id }) => id));
		for (const [id, wait] of waits) {
			if (latest.has(id)) continue;
			clearInterval(wait);
			waits.delete(id);
		}
		for (const report of reports) {
			if (waits.has(report.id)) continue;
			waits.set(
				report.id,
				setInterval(() => checkSilentScan(report), SILENT_SCAN_MS),
			);
		}
	}, [live]);
	useEffect(() => {
		const waits = silentWaits.current;
		return () => {
			for (const wait of waits.values()) clearInterval(wait);
			waits.clear();
		};
	}, []);

	const events = useMemo(
		() => toFeed([...live, ...(history ?? [])]),
		[live, history],
	);
	return { events, connected, historyError: error };
}
