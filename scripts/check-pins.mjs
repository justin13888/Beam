// `mise run check:pins`: every action and image this repository runs or builds
// from is named by content, not by a tag its owner can move.
//
//   - An action or reusable workflow of another repository is `@<commit> # <the release, or branch, it is>`.
//   - An image is `name:tag@sha256:<digest>`. The tag says what the digest is,
//     and Dependabot (.github/dependabot.yml) moves the two together.
//
// Exempt: another stage of the same Containerfile, an image a task built
// (`localhost/`, or a variable with no default), and Beam's own release images,
// which scripts/release-compose.mjs gives their digests as a release attaches
// the file that names them.
//
// The files are the tracked ones, or those of the directory given.

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { basename, join } from "node:path";

const root = process.argv[2] ?? ".";

const pinnedAction = (ref) => /^[\w.-]+\/[\w./-]+@[0-9a-f]{40} # \S+$/.test(ref);
const pinnedImage = (ref) => /^[^\s@]+:[^\s@:/]+@sha256:[0-9a-f]{64}$/.test(ref);
const ownImage = (ref) =>
    /^(localhost\/|\$\{\w+(:\?[^}]*)?\}$|ghcr\.io\/justin13888\/beam-(server|web):)/.test(ref);

/** Every action a workflow or composite action names, as written. */
const actions = (text) =>
    [...text.matchAll(/^\s*(?:-\s+)?uses:\s*(.+?)\s*$/gm)]
        .map((match) => match[1].replace(/^(["'])(.*)\1/, "$2"))
        .filter((ref) => !ref.startsWith("./"));

/** Every image a Containerfile builds from or copies out of. */
function containerfileImages(text) {
    const lines = text.replace(/\\\n/g, " ");
    const stages = new Set();
    const images = [];
    for (const [, from, stage] of lines.matchAll(
        /^FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?/gim,
    )) {
        if (!stages.has(from)) images.push(from);
        if (stage) stages.add(stage);
    }
    for (const [, from] of lines.matchAll(/^(?:COPY|RUN)\s.*?\bfrom=([^\s,]+)/gim))
        if (!stages.has(from)) images.push(from);
    return images;
}

/** Every `image` under `node`: a reference, or a chart's repository and tag. */
function yamlImages(node) {
    if (node === null || typeof node !== "object") return [];
    const images = Object.values(node).flatMap(yamlImages);
    const image = node.image ?? node.container;
    if (typeof image === "string" && !image.includes("{{")) images.push(image);
    else if (typeof image?.repository === "string")
        images.push(`${image.repository}:${image.tag ?? ""}`);
    return images;
}

// Each predicate is run first over what it must refuse and accept, so one
// weakened until it accepts everything fails here.
const sha = "0".repeat(40);
const digest = `sha256:${"0".repeat(64)}`;
const same = (actual, wanted) => JSON.stringify(actual) === JSON.stringify(wanted);
const fixtures = [
    [pinnedAction("actions/checkout@v7"), false],
    [pinnedAction(`actions/checkout@${sha}`), false],
    [pinnedAction(`actions/checkout@${sha.slice(1)} # v7.0.1`), false],
    [pinnedAction(`actions/checkout@${sha} # v7.0.1`), true],
    [pinnedImage("docker.io/caddy:2"), false],
    [pinnedImage(`docker.io/caddy@${digest}`), false],
    [pinnedImage(`docker.io/caddy:2@${digest}`), true],
    // biome-ignore lint/suspicious/noTemplateCurlyInString: Compose's own syntax.
    [ownImage("${IMAGE:-docker.io/caddy:2}"), false],
    [ownImage("ghcr.io/justin13888/beam-server:v1.0.0"), true],
];
const parsed = [
    [actions("  - uses: a/b@v1\n    uses: './x'\n"), ["a/b@v1"]],
    [
        containerfileImages("FROM a:1 AS x\nFROM x\nCOPY --from=x /a /\nCOPY --from=b:2 /a /\n"),
        ["a:1", "b:2"],
    ],
    [yamlImages({ s: [{ image: "a:1" }, { image: { repository: "b", tag: "" } }] }), ["a:1", "b:"]],
];
if (
    fixtures.some(([actual, wanted]) => actual !== wanted) ||
    parsed.some(([actual, wanted]) => !same(actual, wanted))
) {
    console.error("check-pins: its own fixtures fail");
    process.exit(1);
}

const files = process.argv[2]
    ? [...new Bun.Glob("**/*").scanSync({ cwd: root, dot: true })]
    : execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" }).split("\0");

let found = 0;
const loose = [];
const check = (file, refs, pinned) => {
    for (const ref of refs) {
        found += 1;
        if (!pinned(ref)) loose.push(`${file}: ${ref}`);
    }
};
for (const file of files) {
    const read = () => readFileSync(join(root, file), "utf8");
    const image = (ref) => ownImage(ref) || pinnedImage(ref);
    if (/^(Containerfile|Dockerfile)/.test(basename(file)))
        check(file, containerfileImages(read()), image);
    if (!/\.ya?ml$/.test(file)) continue;
    const ci = /^\.github\/(workflows|actions)\//.test(file);
    if (ci) check(file, actions(read()), pinnedAction);
    // A workflow's `image` is a service's container, or a matrix's own list.
    if (ci || /(^|\/)compose[^/]*$|^charts\/[^/]+\/(k8s-smoke\/|values\.yaml$)/.test(file))
        check(file, [Bun.YAML.parse(read())].flat().flatMap(yamlImages), image);
}
if (found === 0) loose.push("no action or image was found: is this the repository's root?");
for (const line of loose) console.error(`not pinned: ${line}`);
console.log(`check-pins: ${found - loose.length} of ${found} are pinned`);
process.exit(loose.length === 0 ? 0 : 1);
