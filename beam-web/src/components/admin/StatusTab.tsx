import { useQuery } from "@tanstack/react-query";
import { AlertCircle, RefreshCw } from "lucide-react";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import {
	cardClass,
	formatTimeAgo,
	formatTimestamp,
	LevelBadge,
	StatBlock,
} from "./shared";

type AdminStatus = components["schemas"]["AdminStatus"];
type RecentScan = components["schemas"]["RecentScan"];

/** Whole-seconds uptime rendered as a compact "3d 4h 12m" string. Seconds
 * are only shown for sub-hour uptimes so long-running processes stay tidy. */
function humanizeUptime(totalSecs: number): string {
	const secs = Math.max(0, Math.floor(totalSecs));
	const days = Math.floor(secs / 86400);
	const hours = Math.floor((secs % 86400) / 3600);
	const minutes = Math.floor((secs % 3600) / 60);
	const seconds = secs % 60;
	const parts: string[] = [];
	if (days) parts.push(`${days}d`);
	if (hours) parts.push(`${hours}h`);
	if (minutes) parts.push(`${minutes}m`);
	if (!days && !hours) parts.push(`${seconds}s`);
	return parts.join(" ") || "0s";
}

function RecentScanRow({ scan }: { scan: RecentScan }) {
	return (
		<div className="px-6 py-3">
			<div className="flex items-center gap-2 mb-1 flex-wrap">
				<LevelBadge level={scan.level} />
				<span
					className="text-xs text-gray-500 ml-auto"
					title={formatTimestamp(scan.created_at)}
				>
					{formatTimeAgo(scan.created_at)}
				</span>
			</div>
			<p className="text-gray-200 text-sm">{scan.message}</p>
		</div>
	);
}

export function StatusTab() {
	const {
		data,
		isLoading: loading,
		error,
		refetch,
		isFetching,
	} = useQuery({
		queryKey: ["admin", "status"],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/status", {
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load system status");
			return data as AdminStatus;
		},
		refetchInterval: 30_000,
	});

	if (error) {
		return (
			<div className={`${cardClass} text-center`}>
				<AlertCircle className="mx-auto text-red-400 mb-3" size={32} />
				<p className="text-red-400 font-medium">Failed to load system status</p>
				<p className="text-gray-500 text-sm mt-1">{error.message}</p>
			</div>
		);
	}

	if (loading || !data) {
		return (
			<div className="px-6 py-12 text-center text-gray-500">
				Loading system status...
			</div>
		);
	}

	const { uptime_secs, version, counts, enrichment, recent_scans } = data;

	return (
		<div className="space-y-8">
			<div className="flex items-center justify-end">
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

			<div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
				<div className={cardClass}>
					<div className="text-sm text-gray-400">Uptime</div>
					<div className="text-2xl font-bold text-white mt-1">
						{humanizeUptime(uptime_secs)}
					</div>
				</div>
				<div className={cardClass}>
					<div className="text-sm text-gray-400">Version</div>
					<div className="text-2xl font-bold text-white mt-1">v{version}</div>
				</div>
			</div>

			<div>
				<h2 className="text-lg font-semibold text-white mb-3">Counts</h2>
				<div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
					<StatBlock label="Users" value={counts.users} />
					<StatBlock label="Libraries" value={counts.libraries} />
					<StatBlock label="Files" value={counts.files} />
				</div>
			</div>

			<div>
				<h2 className="text-lg font-semibold text-white mb-3">
					Enrichment queue
				</h2>
				<div className="grid grid-cols-2 sm:grid-cols-4 gap-4">
					<StatBlock label="Pending" value={enrichment.pending} />
					<StatBlock label="Enriched" value={enrichment.enriched} />
					<StatBlock label="Unmatched" value={enrichment.unmatched} />
					<StatBlock label="Failed" value={enrichment.failed} />
				</div>
			</div>

			<div className="rounded-xl bg-gray-800/30 border border-gray-700/50 overflow-hidden">
				<div className="px-6 py-4 border-b border-gray-700/50">
					<h2 className="text-lg font-semibold text-white">Recent scans</h2>
				</div>
				{recent_scans.length === 0 ? (
					<div className="px-6 py-8 text-center text-gray-500 text-sm">
						No recent scan activity.
					</div>
				) : (
					<div className="divide-y divide-gray-700/30 max-h-96 overflow-y-auto">
						{recent_scans.map((scan) => (
							<RecentScanRow
								key={`${scan.created_at}-${scan.message}`}
								scan={scan}
							/>
						))}
					</div>
				)}
			</div>
		</div>
	);
}
