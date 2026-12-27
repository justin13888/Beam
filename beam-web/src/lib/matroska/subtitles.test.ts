import { describe, expect, it } from "vitest";
import type { TextFormat } from "./demuxer";
import { cueText } from "./subtitles";

describe("cueText", () => {
	it.each<[string, TextFormat, string, string]>([
		["plain text", "subrip", "Hello\r\nthere\n", "Hello\nthere"],
		[
			"shared tags",
			"subrip",
			"<I>Hush</I> <b>now</b>",
			"<i>Hush</i> <b>now</b>",
		],
		[
			"fonts and positions dropped",
			"subrip",
			'{\\an8}<font color="#fff">Up</font> here',
			"Up here",
		],
		["what only looks like markup", "subrip", "I <3 R&B", "I &lt;3 R&amp;B"],
		["a tag left open", "subrip", "<i>Off he went", "<i>Off he went</i>"],
		["tags that cross", "subrip", "<i><b>a</i>b</b>", "<i><b>a</b></i>b"],
		[
			"WebVTT as it is",
			"webvtt",
			"<v Ann>Hi &amp; bye\n",
			"<v Ann>Hi &amp; bye",
		],
		[
			"an ASS event, commas and all",
			"ass",
			"12,0,Default,,0,0,0,,Well, {\\i1}no{\\i0},\\Nnever.",
			"Well, <i>no</i>,\nnever.",
		],
		[
			"ASS styling without a WebVTT word for it",
			"ass",
			"1,0,Sign,,0,0,0,,{\\pos(10,20)\\bord2\\blur1}EXIT",
			"EXIT",
		],
		["an ASS drawing", "ass", "1,0,S,,0,0,0,,{\\p1}m 0 0 l 9 9{\\p0}", ""],
	])("%s", (_, format, stored, expected) => {
		expect(cueText(format, stored)).toBe(expected);
	});
});
