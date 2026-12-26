import type { components } from "@/api.gen";
import { apiClient } from "./apiClient";
import { apiError } from "./problem";

type ScanJob = components["schemas"]["ScanJob"];

/** The problem type of a 404 for a library not scanned since the server started. */
const SCAN_NOT_FOUND = "#scan-not-found";

/**
 * How long a scan under way may report nothing before its job is read. Events
 * drive what is shown, and each one restarts this wait; it is for a scan whose
 * task died without the event that says so.
 */
export const SILENT_SCAN_MS = 60_000;

export function isUnderWay(
	scan: Pick<ScanJob, "state"> | null | undefined,
): boolean {
	return scan?.state === "queued" || scan?.state === "running";
}

/** The library's latest scan, or `null` if none since the server started. */
export async function readLatestScan(
	libraryId: string,
): Promise<ScanJob | null> {
	const { data, error } = await apiClient.GET("/v1/admin/libraries/{id}/scan", {
		params: { path: { id: libraryId } },
		credentials: "include",
	});
	if (!error) return data;
	const failure = apiError(error, "Failed to load the latest scan");
	if (failure.code.endsWith(SCAN_NOT_FOUND)) return null;
	throw failure;
}
