import {
	type QueryClient,
	useMutation,
	useQueries,
	useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import type { components } from "@/api.gen";
import { useAuth } from "@/hooks/auth";
import {
	type AdminEvent,
	readAgain,
	useAdminEvents,
} from "@/hooks/useAdminEventStream";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";

type ScanJob = components["schemas"]["ScanJob"];
type ScanEvent = components["schemas"]["ScanEvent"];

/** What a screen shows of a library's latest scan: the parts of its job that
 * the events of a scan also carry. */
export type LibraryScan = Pick<
	ScanJob,
	"id" | "state" | "progress" | "failure" | "finished_at"
>;

/** The problem type of a 404 for a library not scanned since the server started. */
const SCAN_NOT_FOUND = "#scan-not-found";
/** The problem type of a 409 to a scan of a library already being scanned. */
const SCAN_IN_PROGRESS = "#library-scan-in-progress";

/**
 * How long a scan under way may report nothing before its job is read. Events
 * drive what is shown, and each one restarts this wait; it is for a scan whose
 * task died without the event that says so.
 */
const SILENT_SCAN_MS = 60_000;

const ALL_SCANS_KEY = ["admin", "scan"] as const;
const scanKey = (libraryId: string) => [...ALL_SCANS_KEY, libraryId] as const;

export function isUnderWay(scan: LibraryScan | null | undefined): boolean {
	return scan?.state === "queued" || scan?.state === "running";
}

const STATE_OF_PHASE: Record<ScanEvent["phase"], LibraryScan["state"]> = {
	started: "running",
	progress: "running",
	completed: "succeeded",
	failed: "failed",
};

/** Read again everything a scan of `libraryId` can have changed. */
function refreshLibrary(client: QueryClient, libraryId: string) {
	client.invalidateQueries({ queryKey: ["libraries"] });
	client.invalidateQueries({ queryKey: ["library", libraryId] });
	client.invalidateQueries({ queryKey: ["media", "search", libraryId] });
}

/** Bring the library's shown scan up to date with one event of a scan. */
function applyScanEvent(client: QueryClient, event: AdminEvent) {
	const { scan, library_id: libraryId, occurred_at } = event;
	if (!scan || !libraryId) return;

	const key = scanKey(libraryId);
	const shown = client.getQueryData<LibraryScan | null>(key);
	const sameScan = shown?.id === scan.job_id;
	const state = STATE_OF_PHASE[scan.phase];
	const finished = state === "succeeded" || state === "failed";

	// A report that arrives after its own scan's end says nothing new.
	if (sameScan && !isUnderWay(shown) && !finished) return;
	// The end of a scan other than the one shown under way is either an older
	// scan's, arriving late, or a newer one's whose start was missed. The
	// server knows which.
	const isAnothersEnd = !sameScan && isUnderWay(shown) && finished;
	if (!isAnothersEnd) {
		client.setQueryData<LibraryScan>(key, {
			id: scan.job_id,
			state,
			progress: scan.progress,
			failure: sameScan ? shown.failure : null,
			finished_at: finished ? occurred_at : null,
		});
	}
	// The event does not say why a scan failed; its job does.
	if (finished) readAgain(client, key);
}

/**
 * Each library's latest scan since the server started, kept current by the
 * admin event stream (FR-706). `null` is a library not scanned since then; a
 * library missing from the map is one whose scan is not known, as every one is
 * for a viewer who is not an administrator, for whom nothing is asked.
 */
export function useLibraryScans(
	libraryIds: string[],
): Map<string, LibraryScan | null> {
	const { user } = useAuth();
	const isAdmin = user?.is_admin ?? false;
	const queryClient = useQueryClient();

	useAdminEvents({
		enabled: isAdmin,
		onEvent: (event) => applyScanEvent(queryClient, event),
		// A scan can start and finish while the stream is closed.
		onOpen: () => readAgain(queryClient, ALL_SCANS_KEY),
	});

	const results = useQueries({
		queries: libraryIds.map((id) => ({
			queryKey: scanKey(id),
			queryFn: async (): Promise<LibraryScan | null> => {
				const { data, error } = await apiClient.GET(
					"/v1/admin/libraries/{id}/scan",
					{ params: { path: { id } }, credentials: "include" },
				);
				if (!error) return data;
				const failure = apiError(error, "Failed to load the latest scan");
				if (failure.code.endsWith(SCAN_NOT_FOUND)) return null;
				throw failure;
			},
			enabled: isAdmin,
			refetchInterval: (query: {
				state: { data: LibraryScan | null | undefined };
			}) => (isUnderWay(query.state.data) ? SILENT_SCAN_MS : false),
		})),
	});

	const scans = new Map<string, LibraryScan | null>();
	libraryIds.forEach((id, index) => {
		const scan = results[index].data;
		if (scan !== undefined) scans.set(id, scan);
	});

	// However a scan's end was learned of -- its event, or its job read again
	// after a gap -- what the library holds is read again once.
	const finishedScans = useRef(new Map<string, string | null>());
	useEffect(() => {
		for (const [libraryId, scan] of scans) {
			const finished = scan && !isUnderWay(scan) ? scan.id : null;
			const before = finishedScans.current.get(libraryId);
			finishedScans.current.set(libraryId, finished);
			// Nothing before is the first read: the library was read with it.
			if (before !== undefined && finished && before !== finished) {
				refreshLibrary(queryClient, libraryId);
			}
		}
	});
	return scans;
}

/** Ask for a scan of a library, whose progress then arrives as events. */
export function useStartScan() {
	const queryClient = useQueryClient();
	return useMutation({
		mutationFn: async (
			libraryId: string,
		): Promise<"started" | "already-running"> => {
			const { data, error } = await apiClient.POST(
				"/v1/admin/libraries/{id}/scan",
				{ params: { path: { id: libraryId } }, credentials: "include" },
			);
			if (!error) {
				// Its events may have overtaken this answer; they are newer.
				queryClient.setQueryData<LibraryScan | null>(
					scanKey(libraryId),
					(shown) => (shown?.id === data.id ? shown : data),
				);
				return "started";
			}
			const failure = apiError(error, "Failed to scan library");
			// Creating a library scans it at once, so this is an ordinary answer:
			// the scan being asked for is already under way.
			if (failure.code.endsWith(SCAN_IN_PROGRESS)) {
				readAgain(queryClient, scanKey(libraryId));
				return "already-running";
			}
			throw failure;
		},
		onSuccess: (_, libraryId) => refreshLibrary(queryClient, libraryId),
	});
}
