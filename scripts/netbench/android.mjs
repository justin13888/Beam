// `mise run perf:network android`, over the stack and the device android.sh
// prepared: one run of NetworkBench.kt for each play.

import { execFileSync } from "node:child_process";
import {
    films,
    forget,
    host,
    PROFILES,
    REPEATS,
    shape,
    signIn,
    spread,
    TITLES,
} from "./stack.mjs";

const { NETBENCH_ADB: adb, NETBENCH_FINGERPRINT, NETBENCH_PUBLIC_ORIGIN } = process.env;

function play(title) {
    const args = {
        class: "dev.beam.android.e2e.NetworkBench",
        beamServerA: NETBENCH_PUBLIC_ORIGIN,
        beamDex: "https://10.0.2.2:5558",
        beamIssuer: "http://dex.beam.localhost:5556/dex",
        beamCertificateSha256: NETBENCH_FINGERPRINT,
        // One word, since the device's shell splits it again.
        beamBenchTitle: `'${title}'`,
    };
    const printed = execFileSync(
        adb,
        [
            "shell",
            "am",
            "instrument",
            "-w",
            "-r",
            ...Object.entries(args).flatMap(([name, value]) => ["-e", name, value]),
            "dev.beam.android.debug.test/androidx.test.runner.AndroidJUnitRunner",
        ],
        { encoding: "utf8", timeout: 420_000 },
    );
    const measured = /INSTRUMENTATION_STATUS: netbench=(\{.*\})/.exec(printed);
    if (!measured) throw new Error(`nothing was measured:\n${printed.slice(0, 4000)}`);
    return JSON.parse(measured[1]);
}

const session = await signIn();
const catalogue = await films(session);
// Signs the app in, over a network that is not in the way.
play(TITLES.mp4);
const image = execFileSync(adb, ["shell", "getprop", "ro.build.fingerprint"], { encoding: "utf8" });
console.log(`${host()}\n${image.trim()}, ${REPEATS} plays each: median (lowest-highest), in seconds\n`);
console.log("| Network | Container | First picture | After a seek | Stalls | Stalled |");
console.log("|---|---|---|---|---|---|");
const seconds = (value) => (value === null ? null : value / 1000);
for (const [name, profile] of Object.entries(PROFILES)) {
    for (const [container, film] of Object.entries(catalogue)) {
        const runs = [];
        for (let run = 0; run < REPEATS; run++) {
            shape(null);
            await forget(session, film);
            shape(profile);
            runs.push(play(TITLES[container]));
        }
        const column = (key) => spread(runs.map((run) => seconds(run[key])));
        const stalls = spread(runs.map((run) => run.stalls), 0);
        console.log(
            `| ${name} | ${container} | ${column("start")} | ${column("seek")} | ${stalls} | ${column("stalled")} |`,
        );
    }
}
shape(null);
console.log(`\n${host()}`);
