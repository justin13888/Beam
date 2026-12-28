# Committed real-media probe fixtures

Small real containers used by the probe test suite to exercise
[`VideoFileMetadata::from_path`](../../src/probe/metadata.rs) against actual
demuxed streams. See GitHub issue #92.

## Why these are committed (and not synthesized at test time)

CI runs these tests against the FFmpeg the server image ships
(`scripts/build-ffmpeg.sh`), so that they prove what an installed Beam can read.
That build has no muxer and one encoder, MJPEG, so it can write no media. The
files are generated **once** with a full FFmpeg instead, and are well under the
suite's size budget. Tests that need uncompressed media of an exact shape write
their own, with `tests/support/matroska.rs`.

## Fixtures

| File            | Video | Audio | Container |
|-----------------|-------|-------|-----------|
| `h264_aac.mp4`  | H.264 | AAC   | MP4 (faststart) |
| `h264.mkv`      | H.264 | —     | Matroska  |
| `hevc.mp4`      | HEVC  | —     | MP4 (faststart, `hvc1` tag) |
| `hevc.mkv`      | HEVC  | —     | Matroska  |
| `av1.mp4`       | AV1   | —     | MP4 (faststart) |
| `av1.mkv`       | AV1   | —     | Matroska  |
| `av1.webm`      | AV1   | —     | WebM      |
| `vp9_opus.webm` | VP9   | Opus  | WebM      |
| `h264_aac_moov_at_end.mp4` | H.264 | AAC | MP4 (`moov` after `mdat`) |

`h264_aac_moov_at_end.mp4` is the one larger fixture (90 KB, 160x120, 4s):
it is written without `+faststart`, so its `moov` index sits after a `mdat`
bigger than the probe's 32 KiB I/O buffer. Probing it has FFmpeg seek the
opened handle past that buffer and back (issue #238); the other fixtures are
small enough to be read whole without a seek.

`formats/sample.<extension>` is one file, 1.5 seconds long, for every extension
the indexer takes (`VIDEO_EXTENSIONS`), each with codecs that extension usually
holds; the test that reads them names the codecs, and fails for an extension
with no sample. The rest hold what a test needs that no sample has:

| File | What it holds |
|------|---------------|
| `mpeg2video_chapters.mkv` | Three seconds with three chapters |
| `mpeg2video_from_10s.ts`  | Six seconds whose timestamps start at ten; frame `i` is a flat grey of luma `16 + i` |
| `mpeg4_live.mkv`          | A Matroska file with no duration, written as a live one |

Audio streams are included in `h264_aac.mp4` (AAC-in-MP4) and `vp9_opus.webm`
(Opus-in-WebM) so audio probing is covered on real streams in both major
container families.

## Regeneration

`generate.sh` writes `formats/` and the three files above, in a container; its
header has the command. The others were generated with a system FFmpeg built with libx264/libx265/libaom-av1/libvpx-vp9
(the repo was created with FFmpeg 8.1.1). All inputs are synthetic
(`testsrc2` video, `sine` audio) so no third-party media is embedded.

```sh
V="testsrc2=size=64x64:rate=15:duration=0.6"
A="sine=frequency=440:duration=0.6:sample_rate=44100"
FF="ffmpeg -hide_banner -loglevel error -y"

$FF -f lavfi -i "$V" -f lavfi -i "$A" -c:v libx264 -preset ultrafast -crf 40 \
    -pix_fmt yuv420p -c:a aac -b:a 24k -movflags +faststart h264_aac.mp4
$FF -f lavfi -i "$V" -c:v libx264 -preset ultrafast -crf 40 -pix_fmt yuv420p h264.mkv
$FF -f lavfi -i "$V" -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p \
    -tag:v hvc1 -movflags +faststart hevc.mp4
$FF -f lavfi -i "$V" -c:v libx265 -preset ultrafast -crf 40 -pix_fmt yuv420p hevc.mkv
$FF -f lavfi -i "$V" -c:v libaom-av1 -cpu-used 8 -crf 50 -b:v 0 -pix_fmt yuv420p \
    -movflags +faststart av1.mp4
$FF -f lavfi -i "$V" -c:v libaom-av1 -cpu-used 8 -crf 50 -b:v 0 -pix_fmt yuv420p av1.mkv
$FF -f lavfi -i "$V" -c:v libaom-av1 -cpu-used 8 -crf 50 -b:v 0 -pix_fmt yuv420p av1.webm
$FF -f lavfi -i "$V" -f lavfi -i "$A" -c:v libvpx-vp9 -crf 50 -b:v 0 -pix_fmt yuv420p \
    -c:a libopus -b:a 24k vp9_opus.webm
# No +faststart: the moov index is written after the mdat (FFmpeg 8.1.2).
$FF -f lavfi -i "testsrc2=size=160x120:rate=15:duration=4" \
    -f lavfi -i "sine=frequency=440:duration=4:sample_rate=44100" \
    -c:v libx264 -preset ultrafast -crf 30 -pix_fmt yuv420p -c:a aac -b:a 24k \
    -map_metadata -1 -fflags +bitexact -flags:v +bitexact -flags:a +bitexact \
    h264_aac_moov_at_end.mp4
```
