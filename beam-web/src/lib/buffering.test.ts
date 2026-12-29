import { expect, it } from "vitest";
import { bufferGoal } from "./buffering";

// The core's own cases: `capability/buffering.rs` in beam-client-core.

const MIB = 1024 * 1024;

it.each([
	[8_000_000, 512, false, 60_000, 128],
	[8_000_000, 512, true, 20_000, 128],
	[80_000_000, 4_096, false, 13_421, 128],
	[80_000_000, 4_096, true, 13_421, 128],
	[8_000_000, 192, false, 50_331, 48],
	[8_000_000, 1, false, 16_777, 16],
	[null, 512, false, 60_000, 128],
	[0, 512, false, 60_000, 128],
])(
	"holds a film of %s bit/s in %s MiB, metered: %s, for %s ms and %s MiB",
	(averageBps, memoryMib, isMetered, aheadMs, aheadMib) => {
		expect(bufferGoal(averageBps, memoryMib * MIB, isMetered)).toEqual({
			aheadMs,
			aheadBytes: aheadMib * MIB,
		});
	},
);
