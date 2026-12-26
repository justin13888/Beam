import { Link } from "@tanstack/react-router";
import { Radio } from "lucide-react";
import {
	type AdminEvent,
	useAdminEventStream,
} from "@/hooks/useAdminEventStream";
import { scanSummary } from "./ScanStatus";
import { CategoryBadge, formatTimestamp, LevelBadge } from "./shared";

/** What an event's payload adds to its message. */
function EventDetail({ scan, enrichment }: AdminEvent) {
	// A failed scan's message already says so, and its event does not say why.
	if (scan && scan.phase !== "failed") {
		return (
			<p className="text-xs text-gray-500 mt-1">
				{scanSummary({
					state: scan.phase === "completed" ? "succeeded" : "running",
					progress: scan.progress,
					failure: null,
				})}
			</p>
		);
	}
	if (enrichment?.status === "unmatched" || enrichment?.status === "failed") {
		return (
			<Link
				to="/admin"
				search={{ tab: "metadata", media: enrichment.media_id }}
				className="text-xs text-cyan-400 hover:text-cyan-300"
			>
				Fix match
			</Link>
		);
	}
	return null;
}

/** Recent admin events, and new ones as they happen (FR-604). */
export function LiveActivity() {
	const { events, connected, historyError } = useAdminEventStream(true);
	return (
		<section
			aria-label="Live activity"
			className="rounded-xl bg-gray-800/30 border border-gray-700/50 overflow-hidden"
		>
			<div className="px-6 py-4 border-b border-gray-700/50 flex items-center justify-between">
				<h2 className="text-lg font-semibold text-white flex items-center gap-2">
					<Radio
						size={16}
						className={connected ? "text-emerald-400" : "text-gray-600"}
					/>
					Live Activity
				</h2>
				<span className="text-xs text-gray-500">
					{connected ? "Connected" : "Connecting…"}
				</span>
			</div>
			{historyError && (
				<p className="px-6 py-3 text-sm text-amber-400">
					{historyError.message}. New events still appear here.
				</p>
			)}
			{events.length === 0 ? (
				<div className="px-6 py-8 text-center text-gray-500 text-sm">
					Waiting for scans and other admin events…
				</div>
			) : (
				<ul className="divide-y divide-gray-700/30 max-h-80 overflow-y-auto">
					{events.map((event) => (
						// A running scan is one row that its reports update.
						<li key={event.scan?.job_id ?? event.id} className="px-6 py-3">
							<div className="flex items-center gap-2 mb-1 flex-wrap">
								<LevelBadge level={event.level} />
								<CategoryBadge category={event.category} />
								{event.library_name && (
									<span className="text-xs text-gray-500">
										{event.library_name}
									</span>
								)}
								<span className="text-xs text-gray-500 ml-auto">
									{formatTimestamp(event.occurred_at)}
								</span>
							</div>
							<p className="text-gray-200 text-sm">{event.message}</p>
							<EventDetail {...event} />
						</li>
					))}
				</ul>
			)}
		</section>
	);
}
