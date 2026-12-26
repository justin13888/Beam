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
			<p className="text-xs text-muted-foreground mt-1">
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
				className="text-xs text-link hover:text-link"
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
			className="rounded-xl bg-card border border-border overflow-hidden"
		>
			<div className="px-6 py-4 border-b border-border flex items-center justify-between">
				<h2 className="text-lg font-semibold text-foreground flex items-center gap-2">
					<Radio
						size={16}
						className={connected ? "text-success" : "text-muted-foreground"}
					/>
					Live Activity
				</h2>
				<span className="text-xs text-muted-foreground">
					{connected ? "Connected" : "Connecting…"}
				</span>
			</div>
			{historyError && (
				<p className="px-6 py-3 text-sm text-warning">
					{historyError.message}. New events still appear here.
				</p>
			)}
			{events.length === 0 ? (
				<div className="px-6 py-8 text-center text-muted-foreground text-sm">
					Waiting for scans and other admin events…
				</div>
			) : (
				<ul className="divide-y divide-border max-h-80 overflow-y-auto">
					{events.map((event) => (
						// A running scan is one row that its reports update.
						<li key={event.scan?.job_id ?? event.id} className="px-6 py-3">
							<div className="flex items-center gap-2 mb-1 flex-wrap">
								<LevelBadge level={event.level} />
								<CategoryBadge category={event.category} />
								{event.library_name && (
									<span className="text-xs text-muted-foreground">
										{event.library_name}
									</span>
								)}
								<span className="text-xs text-muted-foreground ml-auto">
									{formatTimestamp(event.occurred_at)}
								</span>
							</div>
							<p className="text-foreground text-sm">{event.message}</p>
							<EventDetail {...event} />
						</li>
					))}
				</ul>
			)}
		</section>
	);
}
