import { Radio } from "lucide-react";
import { useAdminEventStream } from "@/hooks/useAdminEventStream";
import { CategoryBadge, formatTimestamp, LevelBadge } from "./shared";

export function LiveActivity() {
	const { events: liveEvents, connected: liveConnected } =
		useAdminEventStream(true);
	return (
		<div className="rounded-xl bg-gray-800/30 border border-gray-700/50 overflow-hidden">
			<div className="px-6 py-4 border-b border-gray-700/50 flex items-center justify-between">
				<h2 className="text-lg font-semibold text-white flex items-center gap-2">
					<Radio
						size={16}
						className={liveConnected ? "text-emerald-400" : "text-gray-600"}
					/>
					Live Activity
				</h2>
				<div className="flex items-center gap-3">
					<span className="text-xs text-gray-500">
						{liveConnected ? "Connected" : "Connecting…"}
					</span>
				</div>
			</div>
			{liveEvents.length === 0 ? (
				<div className="px-6 py-8 text-center text-gray-500 text-sm">
					Waiting for scans and other admin events…
				</div>
			) : (
				<div className="divide-y divide-gray-700/30 max-h-80 overflow-y-auto">
					{liveEvents.map((event) => (
						<div key={event.id} className="px-6 py-3">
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
						</div>
					))}
				</div>
			)}
		</div>
	);
}
