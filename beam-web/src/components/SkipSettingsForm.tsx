import { useId, useState } from "react";
import { readSkipModes, writeSkipModes } from "@/lib/playerPreferences";
import {
	MARKER_KINDS,
	type MarkerKind,
	SKIP_MODES,
	type SkipMode,
} from "@/lib/skipMarkers";

const KIND_LABELS: Record<MarkerKind, string> = {
	recap: "Recaps",
	intro: "Intros",
	credits: "Credits",
	preview: "Previews of the next episode",
};

const MODE_LABELS: Record<SkipMode, string> = {
	button: "Show a button",
	automatic: "Skip automatically",
	off: "Do nothing",
};

/** What the player does about each part of a title that can be skipped. Kept
 * in this browser. */
export function SkipSettingsForm() {
	const [modes, setModes] = useState(readSkipModes);
	const id = useId();
	return (
		<div className="space-y-4">
			{MARKER_KINDS.map((kind) => (
				<div
					key={kind}
					className="flex flex-wrap items-center justify-between gap-3"
				>
					<label htmlFor={`${id}-${kind}`} className="text-sm text-foreground">
						{KIND_LABELS[kind]}
					</label>
					<select
						id={`${id}-${kind}`}
						value={modes[kind]}
						onChange={(event) => {
							const chosen = {
								...modes,
								[kind]: event.target.value as SkipMode,
							};
							setModes(chosen);
							writeSkipModes(chosen);
						}}
						className="rounded-md border border-border bg-card px-3 py-1.5 text-sm text-foreground"
					>
						{SKIP_MODES.map((mode) => (
							<option key={mode} value={mode}>
								{MODE_LABELS[mode]}
							</option>
						))}
					</select>
				</div>
			))}
		</div>
	);
}
