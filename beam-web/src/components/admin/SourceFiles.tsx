import type { components } from "@/api.gen";

type MediaEnrichment = components["schemas"]["MediaEnrichment"];

/** The library and path of each file a title came from. Two titles of one name
 * are told apart by nothing else. */
export function SourceFiles({
	title: { files = [], file_count },
	limit = files.length,
}: {
	title: MediaEnrichment;
	/** The most files to name; the rest are counted. */
	limit?: number;
}) {
	// A server from before the field does not say.
	if (file_count === undefined) return null;
	const shown = files.slice(0, limit);
	const more = file_count - shown.length;
	// Spans, since the list shows this inside a button.
	return (
		<span className="mt-1 block text-xs text-muted-foreground">
			{shown.map(({ file_id, library_name, path }) => (
				<span key={file_id} className="block break-words">
					<span className="font-medium">{library_name}</span>:{" "}
					<span className="font-mono">{path}</span>
				</span>
			))}
			{more > 0 && <span className="block">and {more} more</span>}
			{file_count === 0 && <span className="block">No files present</span>}
		</span>
	);
}
