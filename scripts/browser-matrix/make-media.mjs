// make-media.mjs OUT: encodes the film cases.mjs describes, four seconds of a moving
// pattern and a steady tone, and checks that each file holds what its name says.
import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { CASES, VIDEO } from "./cases.mjs";

const out = process.argv[2];
const tracks = join(out, "tracks");
mkdirSync(tracks, { recursive: true });
const ffmpeg = (...args) =>
    execFileSync("ffmpeg", ["-nostdin", "-loglevel", "error", "-y", ...args], { stdio: "inherit" });

const ENCODE_VIDEO = {
    h264: ["libx264", "-preset", "veryfast", "-level", "3.1", "-bf", "2"],
    hevc: ["libx265", "-preset", "veryfast", "-tag:v", "hvc1"],
    vp9: ["libvpx-vp9", "-deadline", "realtime", "-cpu-used", "6", "-level", "3.1", "-b:v", "2M"],
    av1: ["libsvtav1", "-preset", "10", "-crf", "35"],
};
const TRANSFER = { hdr10: "smpte2084", hlg: "arib-std-b67" };
// HDR10's static metadata: a P3 mastering display of 1000 nits.
const MASTERING = "master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400";

for (const name of Object.keys(VIDEO)) {
    const [codec, variant] = name.split("-");
    const [encoder, ...settings] = ENCODE_VIDEO[codec];
    const transfer = TRANSFER[variant];
    const colour = transfer ? ["bt2020", transfer, "bt2020nc"] : ["bt709", "bt709", "bt709"];
    const [primaries, trc, matrix] = colour;
    const pixels = variant ? "yuv420p10le" : "yuv420p";
    const x265 = ["log-level=error:level-idc=3.1:repeat-headers=1"];
    if (variant === "hdr10") x265.push("hdr10=1", MASTERING);
    ffmpeg(
        "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=24:duration=4",
        "-vf", `scale=out_color_matrix=${transfer ? "bt2020" : "bt709"}:out_range=tv,format=${pixels},`
            + `setparams=range=tv:color_primaries=${primaries}:color_trc=${trc}:colorspace=${matrix}`,
        "-c:v", encoder, ...settings,
        ...(codec === "hevc" ? ["-x265-params", x265.join(":")] : []),
        "-g", "24", "-color_primaries", primaries, "-color_trc", trc, "-colorspace", matrix,
        "-color_range", "tv", join(tracks, `${name}.mkv`),
    );
}

const ENCODE_AUDIO = {
    aac: ["aac"], opus: ["libopus"], flac: ["flac"], ac3: ["ac3"], eac3: ["eac3"],
    dts: ["dca", "-strict", "-2"], truehd: ["truehd", "-strict", "-2"],
};
for (const [name, encoder] of Object.entries(ENCODE_AUDIO)) {
    ffmpeg("-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=4",
        "-af", "volume=6dB", "-ac", "2", "-c:a", ...encoder, join(tracks, `${name}.mka`));
}

for (const { file, video, audio, container } of CASES) {
    const path = join(out, file);
    ffmpeg("-i", join(tracks, `${video}.mkv`), "-i", join(tracks, `${audio}.mka`),
        "-map", "0:v", "-map", "1:a", "-c", "copy", "-strict", "-2",
        ...(container === "mp4" ? ["-movflags", "+faststart"] : []),
        ...(container === "mp4" && video.startsWith("hevc") ? ["-tag:v", "hvc1"] : []),
        path);
    const { streams } = JSON.parse(
        execFileSync("ffprobe", ["-v", "error", "-show_streams", "-of", "json", path], { encoding: "utf8" }));
    const [codec, variant] = video.split("-");
    const [picture, sound] = streams;
    const found = [picture.codec_name, picture.pix_fmt, picture.color_transfer, sound.codec_name];
    const wanted = [codec, variant ? "yuv420p10le" : "yuv420p", TRANSFER[variant] ?? "bt709", audio];
    if (found.join() !== wanted.join())
        throw new Error(`${file} holds ${found}, not ${wanted}`);
}
