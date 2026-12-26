import { AlertTriangle, Clock, RefreshCw } from "lucide-react";
import type { ReactNode } from "react";
import type { components } from "@/api.gen";
import type { LibraryScan } from "./libraryScans";
import { formatTimeAgo } from "./shared";

type Library = components["schemas"]["Library"];
type ScanProgress = components["schemas"]["ScanProgress"];

/** What a finished scan did, naming only what it did any of. */
function changes(progress: ScanProgress): string {
	const counts: [number, string][] = [
		[progress.added_count, "added"],
		[progress.changed_count, "changed"],
		[progress.relinked_count, "moved"],
		[progress.restored_count, "restored"],
		[progress.marked_missing_count, "missing"],
		[progress.purged_count, "removed"],
		[progress.deferred_count, "still being written"],
		[progress.failed_count, "could not be read"],
	];
	const named = counts
		.filter(([count]) => count > 0)
		.map(([count, what]) => `${count} ${what}`);
	return named.length > 0 ? named.join(", ") : "no changes";
}

/** A scan in a line: where it is, what it did, or why it failed. */
export function scanSummary({
	state,
	progress,
	failure,
}: Pick<LibraryScan, "state" | "progress" | "failure">): string {
	switch (state) {
		case "queued":
			return "Waiting to scan";
		case "running":
			return progress.total_count == null
				? `Scanning, ${progress.processed_count} files so far`
				: `Scanning ${progress.processed_count} of ${progress.total_count} files`;
		case "succeeded":
			return `Scanned: ${changes(progress)}`;
		case "failed":
			return failure ? `Scan failed: ${failure}` : "Scan failed";
	}
}

const BADGE_TONES = {
	active: "bg-amber-500/15 text-amber-400 border-amber-500/20",
	good: "bg-emerald-500/15 text-emerald-400 border-emerald-500/20",
	bad: "bg-red-500/15 text-red-400 border-red-500/20",
	idle: "bg-gray-500/15 text-gray-400 border-gray-500/20",
};

function Badge({
	tone,
	icon,
	children,
}: {
	tone: keyof typeof BADGE_TONES;
	icon?: ReactNode;
	children: ReactNode;
}) {
	return (
		<span
			className={`inline-flex shrink-0 items-center gap-1.5 px-2.5 py-1 rounded-full text-xs font-medium border ${BADGE_TONES[tone]}`}
		>
			{icon}
			{children}
		</span>
	);
}

/** Whether the library's last scan started and never finished. The server
 * records the finish of a scan that succeeded alone. */
function wasCutShort(library: Library): boolean {
	const { last_scan_started_at: started, last_scan_finished_at: finished } =
		library;
	return (
		started != null &&
		(finished == null || Date.parse(started) > Date.parse(finished))
	);
}

/**
 * Where a library's scanning stands. `scan` is its latest since the server
 * started, `null` for none and `undefined` while that is unknown. The library's
 * own timestamps never say it is being scanned: they cannot tell a scan under
 * way from one that failed.
 */
export function ScanBadge({
	library,
	scan,
}: {
	library: Library;
	scan: LibraryScan | null | undefined;
}) {
	switch (scan?.state) {
		case "queued":
			return (
				<Badge tone="active" icon={<Clock size={12} />}>
					Scan queued
				</Badge>
			);
		case "running":
			return (
				<Badge
					tone="active"
					icon={<RefreshCw size={12} className="animate-spin" />}
				>
					Scanning...
				</Badge>
			);
		case "failed":
			return (
				<Badge tone="bad" icon={<AlertTriangle size={12} />}>
					Scan failed
				</Badge>
			);
	}
	if (scan === null && wasCutShort(library)) {
		return (
			<Badge tone="bad" icon={<AlertTriangle size={12} />}>
				Last scan did not finish
			</Badge>
		);
	}
	const finishedAt = scan?.finished_at ?? library.last_scan_finished_at;
	if (finishedAt) {
		return (
			<Badge tone="good" icon={<Clock size={12} />}>
				{formatTimeAgo(finishedAt)}
			</Badge>
		);
	}
	return <Badge tone="idle">Not scanned</Badge>;
}

/** The progress of a scan under way, or what became of a finished one. */
export function ScanReport({ scan }: { scan: LibraryScan }) {
	const { state, progress } = scan;
	return (
		<div className="space-y-1.5 text-sm">
			<p className={state === "failed" ? "text-red-400" : "text-gray-400"}>
				{scanSummary(scan)}
			</p>
			{state === "running" && (
				<progress
					aria-label="Scan progress"
					className="block h-1.5 w-full accent-cyan-500"
					// Without a value the bar is indeterminate, which a scan is
					// until its walk has counted the files.
					value={
						progress.total_count == null ? undefined : progress.processed_count
					}
					max={progress.total_count || 1}
				/>
			)}
		</div>
	);
}
