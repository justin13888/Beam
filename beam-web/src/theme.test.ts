import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/** Linear-light sRGB. */
type Rgb = [number, number, number];

const SRC = join(process.cwd(), "src");
const css = readFileSync(join(SRC, "styles.css"), "utf8");

/** The colour tokens one theme's block in `styles.css` declares. */
function tokensOf(selector: string): Map<string, Rgb> {
	const start = css.indexOf(`\n${selector} {`);
	const block = css.slice(start, css.indexOf("\n}", start));
	return new Map(
		[...block.matchAll(/--([\w-]+): oklch\(([\d.]+) ([\d.]+) ([\d.]+)\)/g)].map(
			([, name, l, c, h]) => [name, linearRgb(Number(l), Number(c), Number(h))],
		),
	);
}

/** OKLCH to linear sRGB, clipped to the gamut a screen shows. */
function linearRgb(lightness: number, chroma: number, hue: number): Rgb {
	const angle = (hue * Math.PI) / 180;
	const a = chroma * Math.cos(angle);
	const b = chroma * Math.sin(angle);
	const l = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const m = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const s = (lightness - 0.0894841775 * a - 1.291485548 * b) ** 3;
	return [
		4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
		-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
		-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
	].map((channel) => Math.min(1, Math.max(0, channel))) as Rgb;
}

/** WCAG 2's contrast ratio. */
function contrast(first: Rgb, second: Rgb): number {
	const [lighter, darker] = [first, second]
		.map(([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b)
		.sort((x, y) => y - x);
	return (lighter + 0.05) / (darker + 0.05);
}

const encode = (c: number) =>
	c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055;
const decode = (c: number) =>
	c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;

/** `over` at 10% on `under`, mixed as a browser does it: gamma-encoded. */
function tint(over: Rgb, under: Rgb): Rgb {
	return over.map((c, i) =>
		decode(0.1 * encode(c) + 0.9 * encode(under[i])),
	) as Rgb;
}

const SURFACES = ["background", "card", "popover", "muted", "accent"];
const TEXTS = ["foreground", "muted-foreground"];
const STATUSES = ["link", "info", "success", "warning", "danger"];
/** WCAG 2 AA for text of any size. */
const AA = 4.5;

describe.each([
	["light", ":root"],
	["dark", ".dark"],
])("the %s theme", (_, selector) => {
	const tokens = tokensOf(selector);
	const color = (name: string): Rgb => {
		const found = tokens.get(name);
		if (!found) throw new Error(`${selector} declares no --${name}`);
		return found;
	};

	it.each(
		SURFACES.flatMap((surface) =>
			[...TEXTS, ...STATUSES].map((text) => [text, surface]),
		),
	)("keeps %s readable on %s", (text, surface) => {
		expect(contrast(color(text), color(surface))).toBeGreaterThanOrEqual(AA);
	});

	it.each(STATUSES)("keeps %s readable on a tint of itself", (status) => {
		for (const surface of ["background", "card"]) {
			const badge = tint(color(status), color(surface));
			expect(contrast(color(status), badge)).toBeGreaterThanOrEqual(AA);
		}
	});

	it.each(["primary", "primary-hover", "destructive"])(
		"keeps the label on a %s button readable",
		(fill) => {
			const label = fill.startsWith("primary")
				? "primary-foreground"
				: "destructive-foreground";
			expect(contrast(color(label), color(fill))).toBeGreaterThanOrEqual(AA);
		},
	);
});

describe("the components", () => {
	it("take every colour from the theme, so both themes reach them", () => {
		const palette =
			/\b(?:bg|text|border|from|via|to|ring|ring-offset|divide|fill|stroke|accent|placeholder|decoration|shadow|outline)-(?:(?:slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-\d+|white|black)\b/g;
		const strays = readdirSync(SRC, { recursive: true, encoding: "utf8" })
			.filter((file) => /(?<!\.test)\.tsx$/.test(file))
			.flatMap((file) =>
				(readFileSync(join(SRC, file), "utf8").match(palette) ?? []).map(
					(found) => `${file}: ${found}`,
				),
			);
		expect(strays).toEqual([]);
	});
});
