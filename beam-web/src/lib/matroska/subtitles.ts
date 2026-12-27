/**
 * Turns subtitles as Matroska stores them into WebVTT cue text, which is what
 * the player draws. Position, colour and font are left behind; italics, bold
 * and underlines are kept.
 */
import type { TextFormat } from "./demuxer";

/** The cue text for one stored subtitle; empty when it shows nothing. */
export function cueText(format: TextFormat, stored: string): string {
	switch (format) {
		case "webvtt":
			return stored.trim();
		case "subrip":
			return markup(stored);
		case "ass":
			return markup(assText(stored));
	}
}

/**
 * The text of one ASS event. Matroska stores the fields of a `Dialogue` line
 * without its times: ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV,
 * Effect, and then the text, commas and all.
 */
function assText(stored: string): string {
	const FIELDS_BEFORE_TEXT = 8;
	const text = stored.split(",").slice(FIELDS_BEFORE_TEXT).join(",");
	// After `\p1` the text is the outline of a shape, until `\p0`.
	let isDrawing = false;
	let out = "";
	for (const [piece] of text.matchAll(/\{[^}]*\}|[^{]+|\{/g)) {
		if (piece.startsWith("{") && piece.endsWith("}")) {
			const drawing = piece.match(/\\p(\d+)/);
			if (drawing) isDrawing = drawing[1] !== "0";
			for (const [, tag, on] of piece.matchAll(/\\([ibu])(\d*)(?=[\\}])/g)) {
				out += on === "0" || on === "" ? `</${tag}>` : `<${tag}>`;
			}
		} else if (!isDrawing) {
			out += piece;
		}
	}
	return out.replace(/\\[Nn]/g, "\n").replace(/\\h/g, "\u00a0");
}

/** SubRip's markup as WebVTT's: the three tags both have, in balance, with
 * everything else that looks like one dropped or escaped. */
function markup(text: string): string {
	const open: string[] = [];
	const closing = (tag: string) => {
		let out = "";
		while (open.includes(tag)) out += `</${open.pop()}>`;
		return out;
	};
	const body = text
		.replace(/\r\n?/g, "\n")
		// Position overrides some SubRip files borrow from ASS.
		.replace(/\{\\[^}]*\}/g, "")
		.replace(/<(\/?)([a-z]+)[^<>]*>|[<&]/gi, (whole, slash, name) => {
			if (whole === "&") return "&amp;";
			if (whole === "<") return "&lt;";
			const tag = name.toLowerCase();
			if (!["i", "b", "u"].includes(tag)) return "";
			if (slash) return closing(tag);
			open.push(tag);
			return `<${tag}>`;
		})
		.trim();
	return (
		body +
		open
			.reverse()
			.map((tag) => `</${tag}>`)
			.join("")
	);
}
