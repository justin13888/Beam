// Every file the probe plays, and the type a browser is asked about for it. Read
// by make-media.mjs, which encodes them, by the probe page, and by report.mjs.

/** What each video track is. `codec` is its RFC 6381 string, profile and level as
 * encoded; `colour` is what `MediaCapabilities.decodingInfo` is told of an HDR one. */
const hdr10 = { transferFunction: "pq", colorGamut: "rec2020", hdrMetadataType: "smpteSt2086" };
const hlg = { transferFunction: "hlg", colorGamut: "rec2020" };
export const VIDEO = {
    h264: { label: "H.264", codec: "avc1.64001f" },
    hevc: { label: "HEVC", codec: "hvc1.1.6.L93.90" },
    vp9: { label: "VP9", codec: "vp09.00.31.08" },
    av1: { label: "AV1", codec: "av01.0.05M.08" },
    "h264-10bit": { label: "H.264, 10-bit", codec: "avc1.6e001f" },
    "hevc-10bit": { label: "HEVC, 10-bit", codec: "hvc1.2.4.L93.90" },
    "hevc-hdr10": { label: "HEVC, HDR10", codec: "hvc1.2.4.L93.90", colour: hdr10 },
    "hevc-hlg": { label: "HEVC, HLG", codec: "hvc1.2.4.L93.90", colour: hlg },
    "vp9-10bit": { label: "VP9, 10-bit", codec: "vp09.02.31.10" },
    "vp9-hdr10": { label: "VP9, HDR10", codec: "vp09.02.31.10.01.09.16.09.00", colour: hdr10 },
    "vp9-hlg": { label: "VP9, HLG", codec: "vp09.02.31.10.01.09.18.09.00", colour: hlg },
    "av1-10bit": { label: "AV1, 10-bit", codec: "av01.0.05M.10" },
    "av1-hdr10": { label: "AV1, HDR10", codec: "av01.0.05M.10.0.110.09.16.09.0", colour: hdr10 },
    "av1-hlg": { label: "AV1, HLG", codec: "av01.0.05M.10.0.110.09.18.09.0", colour: hlg },
};

/** The strings beam-web asks about (`AUDIO_CODECS`, playback-capability.ts). */
export const AUDIO = {
    aac: { label: "AAC", codec: "mp4a.40.2" },
    opus: { label: "Opus", codec: "opus" },
    flac: { label: "FLAC", codec: "flac" },
    ac3: { label: "AC-3", codec: "ac-3" },
    eac3: { label: "E-AC-3", codec: "ec-3" },
    dts: { label: "DTS", codec: "dtsc" },
    truehd: { label: "TrueHD", codec: "mlpa" },
};

export const CONTAINER = {
    mp4: { label: "MP4", mime: "video/mp4" },
    mkv: { label: "MKV", mime: "video/x-matroska" },
    webm: { label: "WebM", mime: "video/webm" },
};

/** The four codecs as most files hold them: 8 bits, standard range. */
export const PLAIN = ["h264", "hevc", "vp9", "av1"];
export const DEEP = Object.keys(VIDEO).filter((video) => !PLAIN.includes(video));

const isWebm = (video, audio) => /^(vp9|av1)/.test(video) && audio === "opus";

/** WebM allows only VP9 and AV1 with Opus, of these codecs. */
function combine(container, video, audio) {
    if (container === "webm" && !isWebm(video, audio)) return [];
    // Beam cannot tell a Matroska file that holds only WebM's codecs from a WebM
    // one, and asks about it as WebM.
    const { mime } = CONTAINER[isWebm(video, audio) && container === "mkv" ? "webm" : container];
    const codecs = `codecs="${VIDEO[video].codec}, ${AUDIO[audio].codec}"`;
    return [{
        id: `${container}-${video}-${audio}`,
        file: `${video}-${audio}.${container}`,
        container,
        video,
        audio,
        type: `${mime}; ${codecs}`,
        // The same tracks as the MP4 beam-web would repackage a Matroska file as.
        repackagedType: container === "mp4" ? null : `video/mp4; ${codecs}`,
    }];
}

const containers = Object.keys(CONTAINER);
export const CASES = [
    // Every container with every video codec and every audio codec.
    ...PLAIN.flatMap((video) =>
        containers.flatMap((container) =>
            Object.keys(AUDIO).flatMap((audio) => combine(container, video, audio)))),
    // High bit depth and HDR, with the sound most likely to play.
    ...DEEP.flatMap((video) =>
        containers.flatMap((container) =>
            combine(container, video, container === "webm" ? "opus" : "aac"))),
];
