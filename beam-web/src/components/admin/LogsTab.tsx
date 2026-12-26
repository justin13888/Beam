import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Info, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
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
				<div className="rounded-xl bg-gray-800/40 border border-gray-700/50 p-5 text-center">
					<div className="text-3xl font-bold text-white">{totalCount}</div>
					<div className="text-sm text-gray-400 mt-1">Total Log Entries</div>
				</div>
				<div className="rounded-xl bg-gray-800/40 border border-gray-700/50 p-5 text-center">
					<div className="text-3xl font-bold text-red-400">
						{(logs ?? []).filter((l) => l.level === "error").length}
					</div>
					<div className="text-sm text-gray-400 mt-1">Errors (this page)</div>
				</div>
				<div className="rounded-xl bg-gray-800/40 border border-gray-700/50 p-5 text-center">
					<div className="text-3xl font-bold text-yellow-400">
						{(logs ?? []).filter((l) => l.level === "warning").length}
					</div>
					<div className="text-sm text-gray-400 mt-1">Warnings (this page)</div>
				</div>
			</div>

			<LiveActivity />

			{/* Logs Table */}
			<div className="rounded-xl bg-gray-800/30 border border-gray-700/50 overflow-hidden">
				<div className="px-6 py-4 border-b border-gray-700/50 flex items-center justify-between">
					<h2 className="text-lg font-semibold text-white">System Logs</h2>
					<div className="flex items-center gap-3">
						<span className="text-sm text-gray-500">
							Page {pages.page + 1} of {totalPages} ({totalCount} total)
						</span>
						<Button
							variant="outline"
							size="sm"
							onClick={() => refetch()}
							disabled={isFetching}
							className="border-gray-600 text-gray-300 hover:text-white hover:bg-gray-700"
						>
							<RefreshCw
								size={14}
								className={`mr-2 ${isFetching ? "animate-spin" : ""}`}
							/>
							Refresh
						</Button>
					</div>
				</div>

				{error && (
					<div className="px-6 py-8 text-center">
						<AlertCircle className="mx-auto text-red-400 mb-3" size={32} />
						<p className="text-red-400 font-medium">Failed to load logs</p>
						<p className="text-gray-500 text-sm mt-1">{error.message}</p>
					</div>
				)}

				{loading && (
					<div className="px-6 py-12 text-center text-gray-500">
						Loading logs...
					</div>
				)}

				{!loading && !error && (logs ?? []).length === 0 && (
					<div className="px-6 py-12 text-center">
						<Info className="mx-auto text-gray-600 mb-3" size={32} />
						<p className="text-gray-500">No log entries yet.</p>
						<p className="text-gray-600 text-sm mt-1">
							Logs will appear here when administrative tasks run.
						</p>
					</div>
				)}

				{!loading && !error && (logs ?? []).length > 0 && (
					<div className="divide-y divide-gray-700/30">
						{(logs ?? []).map((log) => (
							<div
								key={log.id}
								className="px-6 py-4 hover:bg-gray-700/20 transition-colors"
							>
								<div className="flex items-start gap-3">
									<div className="flex-1 min-w-0">
										<div className="flex items-center gap-2 mb-1 flex-wrap">
											<LevelBadge level={log.level} />
											<CategoryBadge category={log.category} />
											<span className="text-xs text-gray-500 ml-auto">
												{formatTimestamp(log.created_at)}
											</span>
										</div>
										<p className="text-gray-200 text-sm">{log.message}</p>
										{log.details != null && (
											<details className="mt-2">
												<summary className="text-xs text-gray-500 cursor-pointer hover:text-gray-400">
													Details
												</summary>
												<pre className="mt-1 text-xs text-gray-400 bg-gray-900/50 rounded p-2 overflow-x-auto">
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
