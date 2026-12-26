import { AlertCircle, AlertTriangle, Info } from "lucide-react";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import type { CursorPages } from "@/lib/cursorPages";

type LogLevel = components["schemas"]["LogLevel"];

export const PAGE_SIZE = 50;

export function LevelBadge({ level }: { level: LogLevel }) {
	if (level === "error") {
		return (
			<span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-medium bg-red-900/40 text-red-300 border border-red-700/50">
				<AlertCircle size={12} />
				Error
			</span>
		);
	}
	if (level === "warning") {
		return (
			<span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-medium bg-yellow-900/40 text-yellow-300 border border-yellow-700/50">
				<AlertTriangle size={12} />
				Warning
			</span>
		);
	}
	return (
		<span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-medium bg-cyan-900/40 text-cyan-300 border border-cyan-700/50">
			<Info size={12} />
			Info
		</span>
	);
}

export function CategoryBadge({ category }: { category: string }) {
	const labels: Record<string, string> = {
		library_scan: "Library Scan",
		system: "System",
		auth: "Auth",
	};
	return (
		<span className="inline-block px-2 py-0.5 rounded text-xs text-gray-400 bg-gray-700/50 border border-gray-600/30">
			{labels[category] ?? category}
		</span>
	);
}

export function formatTimestamp(iso: string): string {
	const date = new Date(iso);
	return date.toLocaleString(undefined, {
		dateStyle: "medium",
		timeStyle: "medium",
	});
}

export function formatDate(iso: string): string {
	return new Date(iso).toLocaleDateString(undefined, { dateStyle: "medium" });
}

/** Coarse "X ago" relative time, and the date itself after a month. */
export function formatTimeAgo(iso: string): string {
	const diffMs = Date.now() - new Date(iso).getTime();
	const secs = Math.floor(diffMs / 1000);
	if (secs < 60) return "Just now";
	const mins = Math.floor(secs / 60);
	if (mins < 60) return `${mins}m ago`;
	const hrs = Math.floor(mins / 60);
	if (hrs < 24) return `${hrs}h ago`;
	const days = Math.floor(hrs / 24);
	if (days < 30) return `${days}d ago`;
	return new Date(iso).toLocaleDateString();
}

export const cardClass =
	"rounded-xl bg-gray-800/40 border border-gray-700/50 p-5";

export function StatBlock({
	label,
	value,
}: {
	label: string;
	value: string | number;
}) {
	return (
		<div className={`${cardClass} text-center`}>
			<div className="text-3xl font-bold text-white">{value}</div>
			<div className="text-sm text-gray-400 mt-1">{label}</div>
		</div>
	);
}

/** Previous and Next over a cursor connection; nothing when it is one page. */
export function Pager({
	pages,
	totalPages,
	endCursor,
	disabled,
}: {
	pages: CursorPages;
	totalPages: number;
	/** The cursor the next page is fetched after; `null` on the last page. */
	endCursor: string | null | undefined;
	disabled: boolean;
}) {
	if (pages.page === 0 && endCursor == null) return null;
	return (
		<div className="px-6 py-4 border-t border-gray-700/50 flex items-center justify-between">
			<Button
				variant="outline"
				size="sm"
				onClick={pages.prev}
				disabled={pages.page === 0 || disabled}
				className="border-gray-600 text-gray-300 hover:text-white hover:bg-gray-700"
			>
				Previous
			</Button>
			<span className="text-sm text-gray-500">
				{pages.page + 1} / {totalPages}
			</span>
			<Button
				variant="outline"
				size="sm"
				onClick={() => endCursor != null && pages.next(endCursor)}
				disabled={endCursor == null || disabled}
				className="border-gray-600 text-gray-300 hover:text-white hover:bg-gray-700"
			>
				Next
			</Button>
		</div>
	);
}
