import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Info } from "lucide-react";
import { useState } from "react";
import type { components } from "@/api.gen";
import { useAuth } from "@/hooks/auth";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import { LiveActivity } from "./LiveActivity";
import {
	CATEGORY_LABELS,
	CategoryBadge,
	formatTimestamp,
	LevelBadge,
	PAGE_SIZE,
	Pager,
	RefreshButton,
} from "./shared";

type LogLevel = components["schemas"]["LogLevel"];
type LogCategory = components["schemas"]["AdminLogCategory"];

// Records, so a level or category the server adds cannot be left out.
const LEVEL_OPTIONS: Record<LogLevel, string> = {
	error: "Error",
	warning: "Warning",
	info: "Info",
};
const CATEGORY_OPTIONS: Record<LogCategory, string> = {
	library_scan: CATEGORY_LABELS.library_scan,
	enrichment: CATEGORY_LABELS.enrichment,
	auth: CATEGORY_LABELS.auth,
	system: CATEGORY_LABELS.system,
};

/** Picks one of `options`, or all of them with `undefined`. */
function FilterSelect<T extends string>({
	label,
	all,
	options,
	value,
	onChange,
}: {
	label: string;
	/** What the choice that filters nothing is called. */
	all: string;
	options: Record<T, string>;
	value: T | undefined;
	onChange: (value: T | undefined) => void;
}) {
	return (
		<select
			aria-label={label}
			value={value ?? ""}
			onChange={(e) => onChange((e.target.value || undefined) as T | undefined)}
			className="rounded-md border border-border bg-muted px-2 py-1.5 text-xs text-foreground"
		>
			<option value="">{all}</option>
			{(Object.keys(options) as T[]).map((option) => (
				<option key={option} value={option}>
					{options[option]}
				</option>
			))}
		</select>
	);
}

export function LogsTab() {
	const { isAuthenticated } = useAuth();
	const pages = useCursorPages();
	const [level, setLevel] = useState<LogLevel>();
	const [category, setCategory] = useState<LogCategory>();
	const isFiltered = level !== undefined || category !== undefined;

	const {
		data,
		isLoading: loading,
		error,
		refetch,
		isFetching,
	} = useQuery({
		queryKey: [
			"admin",
			"logs",
			level ?? null,
			category ?? null,
			pages.after ?? null,
		],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/logs", {
				params: {
					query: { level, category, first: PAGE_SIZE, after: pages.after },
				},
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load admin logs");
			return data;
		},
		enabled: isAuthenticated,
	});

	// The connection carries the size of everything the filters select, so the
	// count the stats card shows arrives with the page rather than from a
	// request of its own.
	const logs = data?.items;
	const totalCount = data?.total ?? 0;
	const totalPages = Math.max(1, Math.ceil(totalCount / PAGE_SIZE));
	const endCursor = data?.page_info.has_next_page
		? data.page_info.end_cursor
		: null;

	return (
		<div className="space-y-8">
			{/* Stats */}
			<div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
				<div className="rounded-xl bg-card border border-border p-5 text-center">
					<div className="text-3xl font-bold text-foreground">{totalCount}</div>
					<div className="text-sm text-muted-foreground mt-1">
						{isFiltered ? "Matching Log Entries" : "Total Log Entries"}
					</div>
				</div>
				<div className="rounded-xl bg-card border border-border p-5 text-center">
					<div className="text-3xl font-bold text-danger">
						{(logs ?? []).filter((l) => l.level === "error").length}
					</div>
					<div className="text-sm text-muted-foreground mt-1">
						Errors (this page)
					</div>
				</div>
				<div className="rounded-xl bg-card border border-border p-5 text-center">
					<div className="text-3xl font-bold text-warning">
						{(logs ?? []).filter((l) => l.level === "warning").length}
					</div>
					<div className="text-sm text-muted-foreground mt-1">
						Warnings (this page)
					</div>
				</div>
			</div>

			<LiveActivity />

			{/* Logs Table */}
			<div className="rounded-xl bg-card border border-border overflow-hidden">
				<div className="px-6 py-4 border-b border-border flex flex-wrap items-center justify-between gap-3">
					<h2 className="text-lg font-semibold text-foreground">System Logs</h2>
					<div className="flex flex-wrap items-center gap-3">
						{/* A cursor belongs to the filters it was read under, so
						    changing one starts again from the first page. */}
						<FilterSelect
							label="Level"
							all="All levels"
							options={LEVEL_OPTIONS}
							value={level}
							onChange={(picked) => {
								setLevel(picked);
								pages.reset();
							}}
						/>
						<FilterSelect
							label="Category"
							all="All categories"
							options={CATEGORY_OPTIONS}
							value={category}
							onChange={(picked) => {
								setCategory(picked);
								pages.reset();
							}}
						/>
						<span className="text-sm text-muted-foreground">
							Page {pages.page + 1} of {totalPages} ({totalCount} total)
						</span>
						<RefreshButton onClick={refetch} isFetching={isFetching} />
					</div>
				</div>

				{error && (
					<div className="px-6 py-8 text-center">
						<AlertCircle className="mx-auto text-danger mb-3" size={32} />
						<p className="text-danger font-medium">Failed to load logs</p>
						<p className="text-muted-foreground text-sm mt-1">
							{error.message}
						</p>
					</div>
				)}

				{loading && (
					<div className="px-6 py-12 text-center text-muted-foreground">
						Loading logs...
					</div>
				)}

				{!loading && !error && (logs ?? []).length === 0 && (
					<div className="px-6 py-12 text-center">
						<Info className="mx-auto text-muted-foreground mb-3" size={32} />
						<p className="text-muted-foreground">
							{isFiltered
								? "No log entries match these filters."
								: "No log entries yet."}
						</p>
						{!isFiltered && (
							<p className="text-muted-foreground text-sm mt-1">
								Logs will appear here when administrative tasks run.
							</p>
						)}
					</div>
				)}

				{!loading && !error && (logs ?? []).length > 0 && (
					<div className="divide-y divide-border">
						{(logs ?? []).map((log) => (
							<div
								key={log.id}
								className="px-6 py-4 hover:bg-accent transition-colors"
							>
								<div className="flex items-start gap-3">
									<div className="flex-1 min-w-0">
										<div className="flex items-center gap-2 mb-1 flex-wrap">
											<LevelBadge level={log.level} />
											<CategoryBadge category={log.category} />
											<span className="text-xs text-muted-foreground ml-auto">
												{formatTimestamp(log.created_at)}
											</span>
										</div>
										<p className="text-foreground text-sm">{log.message}</p>
										{log.details != null && (
											<details className="mt-2">
												<summary className="text-xs text-muted-foreground cursor-pointer hover:text-foreground">
													Details
												</summary>
												<pre className="mt-1 text-xs text-muted-foreground bg-card rounded p-2 overflow-x-auto">
													{JSON.stringify(log.details, null, 2)}
												</pre>
											</details>
										)}
									</div>
								</div>
							</div>
						))}
					</div>
				)}

				<Pager
					pages={pages}
					totalPages={totalPages}
					endCursor={endCursor}
					disabled={loading}
				/>
			</div>
		</div>
	);
}
