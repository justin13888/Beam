import { Copy, X } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { toast } from "sonner";
import type { MatroskaPlayback } from "@/lib/matroska/playback";
import {
	type PlaybackStatsInput,
	playbackStats,
	type StatRow,
	type StatsElement,
	statsReport,
} from "@/lib/playbackStats";

const REFRESH_MS = 1000;

const BUTTON =
	"rounded p-1 hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring";

/** Put the stats on the clipboard, to be pasted into a report. */
export async function copyStats(rows: readonly StatRow[]) {
	try {
		await navigator.clipboard.writeText(statsReport(rows));
		toast.success("Stats copied. They don't name the title or your server.");
	} catch {
		toast.error("This browser did not allow copying.");
	}
}

/** What playback is doing, over the picture, read anew every second for as
 * long as it is open. */
export function PlaybackStats({
	playing,
	readAudioIndex,
	video,
	matroska,
	onClose,
}: {
	playing: Omit<PlaybackStatsInput, "audioIndex">;
	/** Which of the source's audio tracks plays now, where that is known. */
	readAudioIndex: () => number | null;
	video: StatsElement | null;
	/** What feeds the element, where the browser does not open the file. */
	matroska: Pick<MatroskaPlayback, "transfer"> | null;
	onClose: () => void;
}) {
	const heading = useId();
	const [, setReadings] = useState(0);
	useEffect(() => {
		const timer = setInterval(() => setReadings((n) => n + 1), REFRESH_MS);
		return () => clearInterval(timer);
	}, []);

	const read = () =>
		playbackStats(
			{ ...playing, audioIndex: readAudioIndex() },
			video,
			matroska?.transfer ?? null,
			window.devicePixelRatio,
		);

	return (
		<section
			aria-labelledby={heading}
			// Solid, so that it reads over any picture in either theme.
			className="pointer-events-auto absolute top-2 left-2 z-10 max-h-[calc(100%-1rem)] max-w-[calc(100%-1rem)] overflow-auto rounded-md bg-popover p-3 text-popover-foreground text-xs"
		>
			<div className="mb-2 flex items-center gap-2">
				<h2 id={heading} className="mr-auto font-semibold">
					Stats for nerds
				</h2>
				<button
					type="button"
					aria-label="Copy stats"
					className={BUTTON}
					onClick={() => copyStats(read())}
				>
					<Copy size={14} />
				</button>
				<button
					type="button"
					aria-label="Close stats"
					className={BUTTON}
					onClick={onClose}
				>
					<X size={14} />
				</button>
			</div>
			<dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 tabular-nums">
				{read().map(({ label, value }) => (
					<div key={label} className="contents">
						<dt className="text-muted-foreground">{label}</dt>
						<dd>{value}</dd>
					</div>
				))}
			</dl>
		</section>
	);
}
