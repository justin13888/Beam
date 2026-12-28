/**
 * Styled subtitles, drawn by libass as JASSUB builds it (ADR-0027). It is a
 * module of its own so that picture subtitles do not download it.
 *
 * JASSUB's own worker is run inside ours, which is what lets its memory be
 * limited, its fonts be only those given to it, and nothing be fetched but the
 * files named here.
 */
import defaultFontUrl from "jassub/dist/default.woff2?url";
import plainGlueUrl from "jassub/dist/wasm/jassub-worker.js?url";
import plainModuleUrl from "jassub/dist/wasm/jassub-worker.wasm?url";
import { ASSRenderer } from "jassub/dist/worker/worker.js";
import type { SubtitleRequest } from "./drawnSubtitles";

/** What one track may take: the file's fonts, libass's caches and the glyphs of
 * the busiest screen, with room to spare. In the 64 KiB pages of WebAssembly. */
const MOST_PAGES = (512 * 1024 * 1024) / 65_536;
const CACHE_MIB = 64;
const CACHED_GLYPHS = 2_000;
const FALLBACK_FONT = "liberation sans";

type Draw = Extract<SubtitleRequest, { type: "draw" }>;
type Add = Extract<SubtitleRequest, { type: "add" }>;

/** Hold every memory made here from now on to `MOST_PAGES`. The module names a
 * far higher limit, and is content with a lower one. */
function limitMemory(): void {
	const { Memory } = WebAssembly;
	WebAssembly.Memory = class extends Memory {
		constructor(asked: WebAssembly.MemoryDescriptor) {
			const maximum = Math.min(asked.maximum ?? MOST_PAGES, MOST_PAGES);
			super({ ...asked, maximum });
		}
	};
}

export async function assRenderer(
	canvas: OffscreenCanvas,
	header: Uint8Array,
	fonts: Uint8Array[],
) {
	limitMemory();
	const renderer = await new ASSRenderer(
		{
			wasmUrl: absolute(plainModuleUrl),
			wasmWorkerUrl: absolute(plainGlueUrl),
			width: canvas.width,
			height: canvas.height,
			subUrl: undefined,
			subContent: text(header),
			fonts: [...fonts, absolute(defaultFontUrl)],
			availableFonts: {},
			defaultFont: FALLBACK_FONT,
			debug: false,
			libassMemoryLimit: CACHE_MIB,
			libassGlyphLimit: CACHED_GLYPHS,
			queryFonts: false,
		},
		async () => undefined,
		canvas,
	);
	let size = "";
	return {
		add({ start, end, bytes }: Add["packet"]): void {
			const lasts = Math.max((end ?? start) - start, 0);
			renderer.processChunk(text(bytes), start * 1000, lasts * 1000);
		},
		draw({ time, width, height, videoWidth, videoHeight }: Draw): void {
			const asked = [width, height, videoWidth, videoHeight].join();
			if (asked !== size) {
				size = asked;
				renderer._resizeCanvas(width, height, videoWidth, videoHeight);
			}
			renderer._draw(time);
		},
	};
}

/** libass reads up to the first zero. */
function text(bytes: Uint8Array): string {
	return new TextDecoder().decode(bytes).split("\0", 1)[0];
}

/** JASSUB imports its glue from where it is itself, not from the page. */
function absolute(url: string): string {
	return new URL(url, self.location.href).href;
}
