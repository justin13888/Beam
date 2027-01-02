// The page half of the probe. For each file: what the browser says it can play,
// then what happens when it is given the file, as `<video src>` gives it.
//
// It trusts no claim of the browser's about playback. A picture is pixels that
// differ from each other, read back through a canvas; sound is a signal reaching
// Web Audio. Neither says the colours or the volume are right.
import { CASES, VIDEO } from "./cases.mjs";

const PLAY_SECONDS = 1.5;
const GIVE_UP_MS = 10_000;

const video = document.querySelector("#video");
const log = document.querySelector("#log");
const start = document.querySelector("#start");
const name = new URLSearchParams(location.search).get("name") ?? "";
const unattended = new URLSearchParams(location.search).has("unattended");

/** What the browser says, before it is given anything. */
async function ask({ type, repackagedType, video: track, audio }) {
    const isSupported = (mime) => globalThis.MediaSource?.isTypeSupported(mime) ?? null;
    const [container, codecs] = type.split("; codecs=");
    const [videoCodec, audioCodec] = codecs.replaceAll('"', "").split(", ");
    let decodingInfo = null;
    try {
        const info = await navigator.mediaCapabilities.decodingInfo({
            type: "file",
            video: {
                contentType: `${container}; codecs="${videoCodec}"`,
                width: 1280, height: 720, bitrate: 2_000_000, framerate: 24,
                ...VIDEO[track].colour,
            },
            audio: {
                contentType: `${container.replace("video/", "audio/")}; codecs="${audioCodec}"`,
                channels: "2", bitrate: audio === "flac" ? 700_000 : 192_000, samplerate: 48_000,
            },
        });
        const { supported, smooth, powerEfficient } = info;
        decodingInfo = { supported, smooth, powerEfficient };
    } catch (error) {
        decodingInfo = { error: `${error.name}: ${error.message}` };
    }
    return {
        canPlayType: video.canPlayType(type),
        isTypeSupported: isSupported(type),
        repackaged: repackagedType && isSupported(repackagedType),
        decodingInfo,
    };
}

const canvas = new OffscreenCanvas(64, 36);
const pixels = canvas.getContext("2d", { willReadFrequently: true });

/** Whether the frame on screen is a picture and not one flat colour. */
function hasPicture() {
    if (!video.videoWidth) return false;
    pixels.clearRect(0, 0, 64, 36);
    pixels.drawImage(video, 0, 0, 64, 36);
    const { data } = pixels.getImageData(0, 0, 64, 36);
    let low = 255;
    let high = 0;
    for (let i = 0; i < data.length; i += 4) {
        low = Math.min(low, data[i + 1]);
        high = Math.max(high, data[i + 1]);
    }
    return high - low > 32;
}

/** Gives the browser the file, and watches until it has played for a while, has
 * refused, or has done neither for too long. */
async function play({ file }, analyser) {
    const samples = new Float32Array(analyser.fftSize);
    let picture = false;
    let sound = false;
    let refused = null;
    video.src = `/media/${file}`;
    video.play().catch((error) => { refused ??= `${error.name}: ${error.message}`; });
    const began = performance.now();
    while (performance.now() - began < GIVE_UP_MS) {
        await new Promise((resolve) => setTimeout(resolve, 50));
        if (video.error) break;
        // A sample of the file before is still in the analyser for a moment.
        if (video.currentTime < 0.3) continue;
        picture ||= hasPicture();
        analyser.getFloatTimeDomainData(samples);
        sound ||= samples.some((sample) => Math.abs(sample) > 0.01);
        if (video.ended || video.currentTime > PLAY_SECONDS) break;
    }
    const played = {
        outcome: picture ? (sound ? "plays" : "no sound") : sound ? "no picture" : "nothing",
        reached: Number(video.currentTime.toFixed(1)),
        error: video.error ? `${video.error.code}: ${video.error.message}` : refused,
    };
    video.pause();
    video.removeAttribute("src");
    video.load();
    await new Promise((resolve) => setTimeout(resolve, 150));
    return played;
}

async function run() {
    start.hidden = true;
    const context = new AudioContext();
    await context.resume();
    const analyser = new AnalyserNode(context, { fftSize: 2048 });
    new MediaElementAudioSourceNode(context, { mediaElement: video }).connect(analyser);
    analyser.connect(context.destination);

    const results = {};
    for (const [index, item] of CASES.entries()) {
        const result = { ...(await ask(item)), ...(await play(item, analyser)) };
        results[item.id] = result;
        log.textContent = `${index + 1}/${CASES.length} ${item.id}: ${result.outcome}\n${log.textContent}`;
    }
    const answer = await fetch(`/result?name=${encodeURIComponent(name)}`, {
        method: "POST",
        body: JSON.stringify({ userAgent: navigator.userAgent, results }),
    });
    log.textContent = `${await answer.text()}\n${log.textContent}`;
}

const begin = () => run().catch((error) => {
    log.textContent = `Failed: ${error.stack}\n${log.textContent}`;
    fetch("/failed", { method: "POST", body: String(error.stack ?? error) });
});
start.addEventListener("click", begin);
if (unattended) begin();
