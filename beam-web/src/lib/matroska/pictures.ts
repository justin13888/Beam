/**
 * Subtitles that are pictures: PGS, from Blu-ray, and VobSub, from DVD.
 *
 * Everything here is read from a file nobody vouches for. Reading past the end
 * throws `RangeError`, as `DataView` does, and what a file may ask to have
 * drawn is bounded; it runs in a worker (`subtitleWorker.ts`), which reports
 * what goes wrong and goes on.
 */
import type { PictureFormat } from "./demuxer";

/** One stored subtitle. */
export interface SubtitlePacket {
	/** In seconds. */
	start: number;
	end: number | null;
	bytes: Uint8Array<ArrayBuffer>;
}

export interface Picture {
	x: number;
	y: number;
	width: number;
	height: number;
	/** RGBA, not premultiplied. */
	pixels: Uint8ClampedArray<ArrayBuffer>;
}

/** What is on the screen at a moment. */
export interface Screen {
	/** The size the pictures were placed for. */
	width: number;
	height: number;
	pictures: Picture[];
}

/** One subtitle track, given its packets in any order. */
export interface PictureTrack {
	add(packet: SubtitlePacket): void;
	/** Let go of every packet: those that come next are from elsewhere in the
	 * file, and what lies between was not read. */
	forget(): void;
	/** What to show at `time`, the same object for as long as it stays, or null
	 * for nothing. */
	at(time: number): Screen | null;
}

export function pictureTrack(
	format: PictureFormat,
	header: Uint8Array,
): PictureTrack {
	return format === "pgs" ? new PgsTrack() : new VobSubTrack(header);
}

/** Twice an ultra high definition disc's, each way. */
const LARGEST_SIDE = 4096;
/** Two are all Blu-ray allows on the screen at once. */
const MOST_PICTURES = 4;

function checkSize(width: number, height: number): void {
	if (width > LARGEST_SIDE || height > LARGEST_SIDE) {
		throw new RangeError(`a picture of ${width}x${height}`);
	}
}

/** The most of one track to hold. A whole film's pictures rarely come to it. */
const MOST_BYTES = 64 * 1024 * 1024;
/** What a packet takes beside its bytes, so that empty ones count too. */
const PACKET_BYTES = 256;

const sizeOf = ({ bytes }: SubtitlePacket) => bytes.length + PACKET_BYTES;

/** Packets in the order they are shown, each start once. Past `MOST_BYTES` the
 * first shown are let go, which the viewer has long passed. */
class Packets {
	#packets: SubtitlePacket[] = [];
	#bytes = 0;

	add(packet: SubtitlePacket): void {
		const at = this.indexAt(packet.start);
		const isHeld = this.#packets[at]?.start === packet.start;
		const [replaced] = this.#packets.splice(
			isHeld ? at : at + 1,
			isHeld ? 1 : 0,
			packet,
		);
		this.#bytes += sizeOf(packet) - (replaced ? sizeOf(replaced) : 0);
		while (this.#bytes > MOST_BYTES) {
			const first = this.#packets.shift();
			if (!first) break;
			this.#bytes -= sizeOf(first);
		}
	}

	clear(): void {
		this.#packets = [];
		this.#bytes = 0;
	}

	/** The last one that starts at or before `time`, or -1. */
	indexAt(time: number): number {
		let [low, high] = [0, this.#packets.length];
		while (low < high) {
			const middle = (low + high) >> 1;
			if (this.#packets[middle].start <= time) low = middle + 1;
			else high = middle;
		}
		return low - 1;
	}

	get(index: number): SubtitlePacket | undefined {
		return this.#packets[index];
	}
}

/** The kinds of PGS segment, and how a display set relates to those before. */
const PALETTE = 0x14;
const OBJECT = 0x15;
const COMPOSITION = 0x16;
const CONTINUES = 0x00;

interface Composition {
	width: number;
	height: number;
	state: number;
	palette: number;
	objects: { id: number; x: number; y: number; crop: Crop | null }[];
}

interface Crop {
	x: number;
	y: number;
	width: number;
	height: number;
}

interface PgsObject {
	width: number;
	height: number;
	runs: Uint8Array[];
}

/** What a display set may refer to: the ones before it, back to the last that
 * stands on its own, may have defined it. */
interface Epoch {
	palettes: Map<number, Uint32Array>;
	objects: Map<number, PgsObject>;
}

class PgsTrack implements PictureTrack {
	readonly #packets = new Packets();
	#shown: { packet: SubtitlePacket; screen: Screen | null } | null = null;

	add(packet: SubtitlePacket): void {
		this.#packets.add(packet);
	}

	forget(): void {
		this.#packets.clear();
		this.#shown = null;
	}

	at(time: number): Screen | null {
		const index = this.#packets.indexAt(time);
		const packet = this.#packets.get(index);
		if (!packet) return null;
		const { start, end } = packet;
		// Most say no end, or none that is one: the next set takes it away.
		if (end !== null && end > start && time >= end) return null;
		if (this.#shown?.packet !== packet) {
			// Before it is drawn, so that one that cannot be is tried only once.
			this.#shown = { packet, screen: null };
			this.#shown.screen = this.#draw(index);
		}
		return this.#shown.screen;
	}

	#draw(index: number): Screen | null {
		let first = index;
		while (first > 0 && this.#continues(first)) first -= 1;
		const epoch: Epoch = { palettes: new Map(), objects: new Map() };
		let composition: Composition | null = null;
		for (let i = first; i <= index; i++) {
			const packet = this.#packets.get(i);
			if (packet) composition = readDisplaySet(packet.bytes, epoch);
		}
		if (!composition || composition.objects.length === 0) return null;
		return compose(composition, epoch);
	}

	#continues(index: number): boolean {
		const bytes = this.#packets.get(index)?.bytes ?? new Uint8Array();
		for (const { kind, body } of segments(bytes)) {
			if (kind === COMPOSITION) {
				return readComposition(body).state === CONTINUES;
			}
		}
		return true;
	}
}

function view(bytes: Uint8Array): DataView {
	return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

function* segments(
	bytes: Uint8Array,
): Generator<{ kind: number; body: DataView }> {
	const HEADER = 3;
	const all = view(bytes);
	let at = 0;
	while (at + HEADER <= bytes.length) {
		const length = all.getUint16(at + 1);
		const body = new DataView(all.buffer, all.byteOffset + at + HEADER, length);
		yield { kind: all.getUint8(at), body };
		at += HEADER + length;
	}
}

function readDisplaySet(bytes: Uint8Array, epoch: Epoch): Composition | null {
	let composition: Composition | null = null;
	for (const { kind, body } of segments(bytes)) {
		if (kind === COMPOSITION) composition = readComposition(body);
		else if (kind === PALETTE) {
			// Colours are of the size of the screen they are for.
			const isHighDefinition = (composition?.height ?? 1080) > 576;
			readPalette(body, epoch, isHighDefinition);
		} else if (kind === OBJECT) readObject(body, epoch);
	}
	return composition;
}

function readComposition(body: DataView): Composition {
	const IS_CROPPED = 0x80;
	const [width, height] = [body.getUint16(0), body.getUint16(2)];
	checkSize(width, height);
	const count = Math.min(body.getUint8(10), MOST_PICTURES);
	const objects: Composition["objects"] = [];
	let at = 11;
	for (let i = 0; i < count; i++) {
		const isCropped = (body.getUint8(at + 3) & IS_CROPPED) !== 0;
		objects.push({
			id: body.getUint16(at),
			x: body.getUint16(at + 4),
			y: body.getUint16(at + 6),
			crop: isCropped
				? {
						x: body.getUint16(at + 8),
						y: body.getUint16(at + 10),
						width: body.getUint16(at + 12),
						height: body.getUint16(at + 14),
					}
				: null,
		});
		at += isCropped ? 16 : 8;
	}
	return {
		width,
		height,
		state: body.getUint8(7),
		palette: body.getUint8(9),
		objects,
	};
}

function readPalette(
	body: DataView,
	{ palettes }: Epoch,
	isHighDefinition: boolean,
): void {
	const id = body.getUint8(0);
	// A later version changes only the entries it names.
	const palette = palettes.get(id) ?? new Uint32Array(256);
	palettes.set(id, palette);
	for (let at = 2; at + 5 <= body.byteLength; at += 5) {
		const [y, cr, cb] = [
			body.getUint8(at + 1),
			body.getUint8(at + 2),
			body.getUint8(at + 3),
		];
		palette[body.getUint8(at)] = colour(
			y,
			cb,
			cr,
			body.getUint8(at + 4),
			isHighDefinition,
		);
	}
}

/** RGBA in memory order, from BT.709 or, for standard definition, BT.601. */
function colour(
	y: number,
	cb: number,
	cr: number,
	alpha: number,
	isHighDefinition: boolean,
): number {
	const [redCr, greenCb, greenCr, blueCb] = isHighDefinition
		? [1.793, 0.213, 0.533, 2.112]
		: [1.596, 0.392, 0.813, 2.017];
	const luma = 1.164 * (y - 16);
	return rgba(
		luma + redCr * (cr - 128),
		luma - greenCb * (cb - 128) - greenCr * (cr - 128),
		luma + blueCb * (cb - 128),
		alpha,
	);
}

const pixel = new Uint8ClampedArray(4);
const pixelWord = new Uint32Array(pixel.buffer);

function rgba(red: number, green: number, blue: number, alpha: number): number {
	pixel.set([red, green, blue, alpha]);
	return pixelWord[0];
}

function readObject(body: DataView, { objects }: Epoch): void {
	const IS_FIRST = 0x80;
	const bytes = new Uint8Array(body.buffer, body.byteOffset, body.byteLength);
	const id = body.getUint16(0);
	if ((body.getUint8(3) & IS_FIRST) === 0) {
		objects.get(id)?.runs.push(bytes.subarray(4));
		return;
	}
	const [width, height] = [body.getUint16(7), body.getUint16(9)];
	checkSize(width, height);
	objects.set(id, { width, height, runs: [bytes.subarray(11)] });
}

function compose(composition: Composition, epoch: Epoch): Screen {
	const palette = epoch.palettes.get(composition.palette);
	const pictures = composition.objects.flatMap(({ id, x, y, crop }) => {
		const object = epoch.objects.get(id);
		if (!object || !palette || object.width * object.height === 0) return [];
		const { width, height } = object;
		const words = new Uint32Array(width * height);
		readRuns(joined(object.runs), width, height, palette, words);
		const pixels = new Uint8ClampedArray(words.buffer);
		return [cropped({ x, y, width, height, pixels }, crop)];
	});
	return { width: composition.width, height: composition.height, pictures };
}

function joined(parts: Uint8Array[]): Uint8Array {
	if (parts.length === 1) return parts[0];
	const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
	let at = 0;
	for (const part of parts) {
		out.set(part, at);
		at += part.length;
	}
	return out;
}

/** Fill `out` from PGS's run lengths. A picture that breaks off is shown as far
 * as it goes. */
function readRuns(
	runs: Uint8Array,
	width: number,
	height: number,
	palette: Uint32Array,
	out: Uint32Array,
): void {
	const IS_LONG = 0x40;
	const HAS_COLOUR = 0x80;
	let at = 0;
	for (let line = 0; line < height; line++) {
		let x = 0;
		while (at < runs.length) {
			const first = runs[at++];
			let [length, entry] = [1, first];
			if (first === 0) {
				const flags = runs[at++] ?? 0;
				if (flags === 0) break;
				length = flags & 0x3f;
				if (flags & IS_LONG) length = (length << 8) | (runs[at++] ?? 0);
				entry = flags & HAS_COLOUR ? (runs[at++] ?? 0) : 0;
			}
			const from = line * width + x;
			x = Math.min(x + length, width);
			out.fill(palette[entry], from, line * width + x);
		}
	}
}

function cropped(picture: Picture, crop: Crop | null): Picture {
	if (!crop) return picture;
	const width = Math.min(crop.width, picture.width - crop.x);
	const height = Math.min(crop.height, picture.height - crop.y);
	if (width <= 0 || height <= 0) {
		return { ...picture, width: 0, height: 0, pixels: new Uint8ClampedArray() };
	}
	const pixels = new Uint8ClampedArray(width * height * 4);
	for (let line = 0; line < height; line++) {
		const from = ((crop.y + line) * picture.width + crop.x) * 4;
		pixels.set(
			picture.pixels.subarray(from, from + width * 4),
			line * width * 4,
		);
	}
	return { x: picture.x, y: picture.y, width, height, pixels };
}

/** How long a DVD subtitle stays that nothing says the end of. */
const VOBSUB_SECONDS = 5;

class VobSubTrack implements PictureTrack {
	readonly #packets = new Packets();
	readonly #palette: number[][];
	readonly #width: number;
	readonly #height: number;
	#shown: { packet: SubtitlePacket; unit: Unit | null } | null = null;

	/** `header` is the text of the `.idx` file. */
	constructor(header: Uint8Array) {
		const text = new TextDecoder().decode(header.subarray(0, 64 * 1024));
		const size = /^size:\s*(\d{1,4})x(\d{1,4})/m.exec(text);
		this.#width = Number(size?.[1]) || 720;
		this.#height = Number(size?.[2]) || 480;
		checkSize(this.#width, this.#height);
		const listed = /^palette:\s*(.*)$/m.exec(text)?.[1] ?? "";
		this.#palette = Array.from(listed.matchAll(/[0-9a-f]{6}/gi), ([entry]) =>
			[0, 2, 4].map((at) => Number.parseInt(entry.slice(at, at + 2), 16)),
		);
	}

	add(packet: SubtitlePacket): void {
		this.#packets.add(packet);
	}

	forget(): void {
		this.#packets.clear();
		this.#shown = null;
	}

	at(time: number): Screen | null {
		const packet = this.#packets.get(this.#packets.indexAt(time));
		if (!packet) return null;
		if (this.#shown?.packet !== packet) {
			this.#shown = { packet, unit: null };
			const { start, end } = packet;
			const lasts = (end ?? start + VOBSUB_SECONDS) - start;
			this.#shown.unit = this.#read(packet.bytes, lasts);
		}
		const { unit } = this.#shown;
		const since = time - packet.start;
		return unit && since >= unit.from && since < unit.until
			? unit.screen
			: null;
	}

	#read(bytes: Uint8Array, lasts: number): Unit {
		const { from, until, colours, alphas, area, fields } = readControl(
			view(bytes),
		);
		const width = area[1] - area[0] + 1;
		const height = area[3] - area[2] + 1;
		if (width <= 0 || height <= 0) throw new RangeError("no picture");
		checkSize(width, height);
		const palette = colours.map((entry, index) => {
			const [red, green, blue] = this.#palette[entry] ?? [
				entry * 17,
				entry * 17,
				entry * 17,
			];
			return rgba(red, green, blue, alphas[index] * 17);
		});
		const words = new Uint32Array(width * height);
		for (const parity of [0, 1]) {
			readField(bytes, fields[parity], parity, width, height, palette, words);
		}
		const pixels = new Uint8ClampedArray(words.buffer);
		return {
			from,
			until: until ?? lasts,
			screen: {
				width: this.#width,
				height: this.#height,
				pictures: [{ x: area[0], y: area[2], width, height, pixels }],
			},
		};
	}
}

/** One DVD subtitle, with when it is shown from its packet's start on. */
interface Unit {
	from: number;
	until: number;
	screen: Screen;
}

/** Read the commands that say when, where and in which colours a DVD subtitle
 * is drawn. */
function readControl(unit: DataView) {
	const SECONDS_PER_TICK = 1024 / 90_000;
	const [START_FORCED, START, STOP, COLOURS, ALPHAS, AREA, FIELDS] = [
		0, 1, 2, 3, 4, 5, 6,
	];
	const control = {
		from: 0,
		until: null as number | null,
		colours: [0, 0, 0, 0],
		alphas: [0, 0, 0, 0],
		area: [0, -1, 0, -1],
		fields: [0, 0],
	};
	const nibbles = (at: number) => {
		const word = unit.getUint16(at);
		return [word & 15, (word >> 4) & 15, (word >> 8) & 15, word >> 12];
	};
	let sequence = unit.getUint16(2);
	for (;;) {
		const seconds = unit.getUint16(sequence) * SECONDS_PER_TICK;
		const next = unit.getUint16(sequence + 2);
		let at = sequence + 4;
		for (let isMore = true; isMore; ) {
			switch (unit.getUint8(at++)) {
				case START_FORCED:
				case START:
					control.from = seconds;
					break;
				case STOP:
					control.until = seconds;
					break;
				case COLOURS:
					control.colours = nibbles(at);
					at += 2;
					break;
				case ALPHAS:
					// Fading out sets them again; the first are the subtitle's.
					if (control.alphas.every((alpha) => alpha === 0)) {
						control.alphas = nibbles(at);
					}
					at += 2;
					break;
				case AREA: {
					const pair = (from: number) => {
						const three = (unit.getUint16(from) << 8) | unit.getUint8(from + 2);
						return [three >> 12, three & 0xfff];
					};
					control.area = [...pair(at), ...pair(at + 3)];
					at += 6;
					break;
				}
				case FIELDS:
					control.fields = [unit.getUint16(at), unit.getUint16(at + 2)];
					at += 4;
					break;
				default:
					isMore = false;
			}
		}
		// The last names itself, and none goes back.
		if (next <= sequence) return control;
		sequence = next;
	}
}

/** Fill every other line of `out` from a DVD subtitle's run lengths. */
function readField(
	bytes: Uint8Array,
	from: number,
	parity: number,
	width: number,
	height: number,
	palette: number[],
	out: Uint32Array,
): void {
	let at = from * 2;
	const nibble = () => {
		const byte = bytes[at >> 1] ?? 0;
		return at++ & 1 ? byte & 15 : byte >> 4;
	};
	for (let line = parity; line < height; line += 2) {
		for (let x = 0; x < width; ) {
			let code = nibble();
			for (const enough of [0x4, 0x10, 0x40]) {
				if (code < enough) code = (code << 4) | nibble();
				else break;
			}
			// No length is the rest of the line.
			const end = code < 4 ? width : Math.min(x + (code >> 2), width);
			out.fill(palette[code & 3], line * width + x, line * width + end);
			x = end;
		}
		at += at & 1;
	}
}
