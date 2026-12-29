import { ExternalLink, Link as LinkIcon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { partsOf } from "@/lib/playbackResume";
import { playlist, requestGrant } from "@/lib/receiver";

const BUTTON =
	"inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground disabled:opacity-50";

/** Hands a version to another player, as a playlist file or a link that opens
 * without signing in for the four hours a media grant lasts (ADR-0022). */
export function OpenElsewhere({
	title,
	source,
	fileId,
}: {
	title: string;
	source: components["schemas"]["MediaSource"];
	/** The part a link is copied for. */
	fileId: string;
}) {
	const [isBusy, setIsBusy] = useState(false);

	async function hand(work: () => Promise<string>) {
		setIsBusy(true);
		try {
			toast.success(await work());
		} catch (error) {
			const reason = error instanceof Error ? error.message : "unknown error";
			toast.error(`Could not make a link to this film: ${reason}`);
		} finally {
			setIsBusy(false);
		}
	}

	const openPlaylist = () =>
		hand(async () => {
			const parts = partsOf(source);
			const entries = await Promise.all(
				parts.map(async (part, index) => ({
					url: (await requestGrant(part.file_id)).url,
					title: parts.length > 1 ? `${title} (part ${index + 1})` : title,
					// What a playlist calls a length it does not know.
					durationSecs: part.duration_secs ?? -1,
				})),
			);
			const file = URL.createObjectURL(
				new Blob([playlist(entries)], { type: "audio/x-mpegurl" }),
			);
			const link = document.createElement("a");
			link.href = file;
			link.download = `${title.replace(/[^\p{L}\p{N} ._-]+/gu, "_")}.m3u8`;
			link.click();
			URL.revokeObjectURL(file);
			return "Open the downloaded playlist in your player. It works for four hours.";
		});

	const copyLink = () =>
		hand(async () => {
			const { url } = await requestGrant(fileId);
			await navigator.clipboard.writeText(url);
			return "Link copied. Anyone who has it can play this file for four hours.";
		});

	return (
		<>
			<button
				type="button"
				className={BUTTON}
				disabled={isBusy}
				onClick={openPlaylist}
			>
				<ExternalLink size={16} />
				Open in another player
			</button>
			<button
				type="button"
				className={BUTTON}
				disabled={isBusy}
				onClick={copyLink}
			>
				<LinkIcon size={16} />
				Copy link
			</button>
		</>
	);
}
