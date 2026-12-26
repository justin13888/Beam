import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Info } from "lucide-react";
import { useAuth } from "@/hooks/auth";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import { LiveActivity } from "./LiveActivity";
import {
	CategoryBadge,
	formatTimestamp,
	LevelBadge,
	PAGE_SIZE,
	Pager,
	RefreshButton,
} from "./shared";

export function LogsTab() {
	const { isAuthenticated } = useAuth();
	const pages = useCursorPages();

	const {
		data,
		isLoading: loading,
		error,
		refetch,
		isFetching,
	} = useQuery({
		queryKey: ["admin", "logs", pages.after ?? null],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/logs", {
				params: { query: { first: PAGE_SIZE, after: pages.after } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load admin logs");
			return data;
		},
		enabled: isAuthenticated,
	});

	// The connection carries the whole log's size, so the count the stats card
	// shows arrives with the page rather than from a request of its own.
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
						Total Log Entries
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
				<div className="px-6 py-4 border-b border-border flex items-center justify-between">
					<h2 className="text-lg font-semibold text-foreground">System Logs</h2>
					<div className="flex items-center gap-3">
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
						<p className="text-muted-foreground">No log entries yet.</p>
						<p className="text-muted-foreground text-sm mt-1">
							Logs will appear here when administrative tasks run.
						</p>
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
