import { AlertCircle, AlertTriangle, Info, RefreshCw } from "lucide-react";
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

type Category =
	| components["schemas"]["AdminLogCategory"]
	| components["schemas"]["AdminEventCategory"];

const CATEGORY_LABELS: Record<Category, string> = {
	library_scan: "Library Scan",
	scan_progress: "Scan Progress",
	enrichment: "Metadata",
	system: "System",
	auth: "Auth",
};

export function CategoryBadge({ category }: { category: Category }) {
	return (
		<span className="inline-block px-2 py-0.5 rounded text-xs text-gray-400 bg-gray-700/50 border border-gray-600/30">
			{CATEGORY_LABELS[category]}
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

export function RefreshButton({
	onClick,
	isFetching,
}: {
	onClick: () => void;
	isFetching: boolean;
}) {
	return (
		<Button
			variant="outline"
			size="sm"
			onClick={() => onClick()}
			disabled={isFetching}
			className="border-gray-600 text-gray-300 hover:text-white hover:bg-gray-700"
		>
			<RefreshCw
				size={14}
				className={`mr-2 ${isFetching ? "animate-spin" : ""}`}
			/>
			Refresh
		</Button>
	);
}

/** In place of a page that could not be loaded at all. */
export function LoadFailure({
	title,
	error,
	onRetry,
}: {
	title: string;
	error: Error;
	onRetry: () => void;
}) {
	return (
		<div className={`${cardClass} text-center`}>
			<AlertCircle className="mx-auto text-red-400 mb-3" size={32} />
			<p className="text-red-400 font-medium">{title}</p>
			{error.message !== title && (
				<p className="text-gray-500 text-sm mt-1">{error.message}</p>
			)}
			<Button
				variant="outline"
				size="sm"
				onClick={() => onRetry()}
				className="mt-4 border-gray-600 text-gray-300 hover:bg-gray-700"
			>
				Retry
			</Button>
		</div>
	);
}

/** Over data that is still shown although reading it again failed. */
export function StaleNotice({
	error,
	updatedAt,
}: {
	error: Error;
	/** When the data shown was read, in epoch milliseconds. */
	updatedAt: number;
}) {
	return (
		<p
			role="alert"
			className="flex items-center gap-2 rounded-lg border border-amber-500/20 bg-amber-500/10 px-4 py-3 text-sm text-amber-300"
		>
			<AlertTriangle size={16} className="shrink-0" />
			Out of date: last updated{" "}
			{formatTimestamp(new Date(updatedAt).toISOString())}. {error.message}.
		</p>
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
