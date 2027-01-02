// Saves each measurement on stdin, a line of JSON, as results/<name>.json, and
// writes the tables of docs/browser-matrix.md from every result there is. With
// nothing on stdin it only rewrites the tables.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { AUDIO, CASES, CONTAINER, DEEP, PLAIN, VIDEO } from "./cases.mjs";
import { isResultName } from "./name.mjs";

const RESULTS = join(import.meta.dirname, "results");
const DOCUMENT = join(import.meta.dirname, "../../docs/browser-matrix.md");
const BEGIN = "<!-- begin: written by scripts/browser-matrix/report.mjs -->";
const END = "<!-- end: written by scripts/browser-matrix/report.mjs -->";

function save({ name, results, ...about }) {
    if (!isResultName(name))
        throw new Error(`a result needs a ?name= of a-z, 0-9 and -, not ${JSON.stringify(name)}`);
    const lines = Object.entries(results).map(
        ([id, result]) => `        ${JSON.stringify(id)}: ${JSON.stringify(result)}`);
    const head = JSON.stringify(about, null, 4).replace(/\n}$/, "");
    writeFileSync(join(RESULTS, `${name}.json`), `${head},\n    "results": {\n${lines.join(",\n")}\n    }\n}\n`);
    console.error(`saved ${name}`);
}

const table = (head, rows) =>
    [head, head.map(() => "---"), ...rows].map((cells) => `| ${cells.join(" | ")} |`).join("\n");

/** What the file did, or that there is no such file. */
function cell(results, container, video, audio) {
    const item = CASES.find((c) => c.container === container && c.video === video && c.audio === audio);
    return item ? (results[item.id]?.outcome ?? "unmeasured") : "–";
}

const accepts = ({ canPlayType, isTypeSupported }) => canPlayType !== "" || isTypeSupported === true;

/** Files for which what the browser said and what it did differ. */
function differences(results) {
    const list = (title, isWrong) => {
        const files = CASES.filter(({ id }) => results[id] && isWrong(results[id])).map(({ file }) => `\`${file}\``);
        return `- **${title}:** ${files.length ? `${files.join(", ")}.` : "none."}`;
    };
    const plays = ({ outcome }) => outcome === "plays";
    return [
        list("`canPlayType` or `isTypeSupported` accepts it, and it does not play", (r) => accepts(r) && !plays(r)),
        list("Both refuse it, and it plays", (r) => !accepts(r) && plays(r)),
        list("`decodingInfo` says supported, and it does not play", (r) => r.decodingInfo.supported === true && !plays(r)),
        list("`decodingInfo` says unsupported, and it plays", (r) => r.decodingInfo.supported === false && plays(r)),
        list("`decodingInfo` refuses the question", (r) => r.decodingInfo.error !== undefined),
    ].join("\n");
}

function section(name) {
    const { results, ...about } = JSON.parse(readFileSync(join(RESULTS, name), "utf8"));
    const facts = [
        about.os && `${about.os} (${about.architecture})`,
        about.gpu && `GPU: ${about.gpu}`,
        about.libavcodec && `system libavcodec ${about.libavcodec}`,
        `measured ${about.date}`,
        `\`${about.userAgent}\``,
    ].filter(Boolean);
    const audio = Object.keys(AUDIO);
    const containers = Object.keys(CONTAINER);
    return [
        `### ${about.browser ?? name.replace(/\.json$/, "")}`,
        `${facts.join("; ")}.`,
        table(
            ["Container", "Video", ...audio.map((a) => AUDIO[a].label)],
            containers.flatMap((c) =>
                PLAIN.filter((v) => CASES.some((item) => item.container === c && item.video === v)).map((v) =>
                    [CONTAINER[c].label, VIDEO[v].label, ...audio.map((a) => cell(results, c, v, a))])),
        ),
        "10-bit and HDR, with AAC in MP4 and MKV and Opus in WebM:",
        table(
            ["Video", ...containers.map((c) => CONTAINER[c].label)],
            DEEP.map((v) =>
                [VIDEO[v].label, ...containers.map((c) => cell(results, c, v, c === "webm" ? "opus" : "aac"))]),
        ),
        "Where its answers and its playback differ:",
        differences(results),
    ].join("\n\n");
}

for await (const line of createInterface({ input: process.stdin })) if (line) save(JSON.parse(line));

const document = readFileSync(DOCUMENT, "utf8");
const [before, rest] = document.split(BEGIN);
const after = rest?.split(END)[1];
if (after === undefined) throw new Error(`${DOCUMENT} has lost the marks its tables go between`);
const sections = readdirSync(RESULTS).filter((file) => file.endsWith(".json")).sort().map(section);
writeFileSync(DOCUMENT, [before + BEGIN, ...sections, END + after].join("\n\n"));
