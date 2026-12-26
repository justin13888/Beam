import { expect, it } from "vitest";
import { resolutionLabel } from "./resolution";

// The cases of `beam-client-core/src/resolution.rs`.
it.each([
	[3400, 480, "4K"],
	[3399, 480, "1440p"],
	[2400, 480, "1440p"],
	[2399, 480, "1080p"],
	[1800, 480, "1080p"],
	[1799, 480, "720p"],
	[1200, 480, "720p"],
	[1199, 480, "480p"],
	[640, 480, "480p"],
	// A scope rip is named by its width; its height is in the 720p band.
	[1920, 804, "1080p"],
	[3840, 1600, "4K"],
	// Below every band the exact dimensions say more.
	[639, 360, "639x360"],
	[null, 1080, "1080p"],
	[0, 1080, "1080p"],
	[1920, null, "1080p"],
	[320, null, null],
	[320, 0, null],
	[null, null, null],
	[0, 0, null],
])("names %sx%s %s", (width, height, label) => {
	expect(resolutionLabel(width, height)).toBe(label);
});
