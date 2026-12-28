/** The most one stored subtitle may come to. A screenful of pictures is under
 * eight megabytes; more than this is a file meant to fill the memory. */
export const LARGEST_SUBTITLE = 16 * 1024 * 1024;

/** Undo the zlib compression Matroska files store most subtitles in, or null
 * where the bytes are damaged or come to more than `limit`. */
export async function inflate(
	bytes: Uint8Array<ArrayBuffer>,
	limit = LARGEST_SUBTITLE,
): Promise<Uint8Array<ArrayBuffer> | null> {
	const stream = new DecompressionStream("deflate");
	const writer = stream.writable.getWriter();
	// Its failures are the reader's too, which is where they are seen.
	writer.write(bytes).catch(() => {});
	writer.close().catch(() => {});
	const reader = stream.readable.getReader();
	const parts: Uint8Array[] = [];
	let length = 0;
	try {
		for (;;) {
			const { done, value } = await reader.read();
			if (done) break;
			length += value.length;
			if (length > limit) {
				await reader.cancel();
				return null;
			}
			parts.push(value);
		}
	} catch {
		return null;
	}
	const out = new Uint8Array(length);
	let at = 0;
	for (const part of parts) {
		out.set(part, at);
		at += part.length;
	}
	return out;
}
