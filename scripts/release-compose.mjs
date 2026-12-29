// The Compose file a release attaches: compose.release.yaml on stdin, naming
// the two images given. A release gives them by digest, so the file installs
// what the release built whatever happens to a tag later.
//
//   bun scripts/release-compose.mjs SERVER_IMAGE WEB_IMAGE < compose.release.yaml

const [server, web] = process.argv.slice(2);
if (!server || !web) throw new Error("usage: release-compose.mjs SERVER_IMAGE WEB_IMAGE");

let text = await Bun.stdin.text();
for (const [name, image] of [
    ["beam-server", server],
    ["beam-web", web],
]) {
    const line = new RegExp(`^( +image: )ghcr\\.io/justin13888/${name}:\\S+ # x-release-please-version$`, "gm");
    const found = text.match(line)?.length ?? 0;
    if (found !== 1) throw new Error(`expected one ${name} image, found ${found}`);
    text = text.replace(line, (_, start) => start + image);
}
process.stdout.write(text);
