# Browser matrix

Beam never transcodes ([ADR-0004](architecture/decisions/ADR-0004-never-transcode.md)), so the browser
decides what plays. This is what each browser did when it was given the files. Every entry was
measured; nothing here is taken from a vendor's documentation, and what nobody has measured says so.

## What has been measured

| Browser | Containers and codecs, decoded in software | 10-bit and HDR, decoded in software | Hardware decoding |
|---|---|---|---|
| Chrome on Linux | [measured](#results) | [measured](#results) | unmeasured |
| Firefox on Linux | [measured](#results) | [measured](#results) | unmeasured |
| Chrome on Windows, macOS, Android | unmeasured | unmeasured | unmeasured |
| Firefox on Windows, macOS, Android | unmeasured | unmeasured | unmeasured |
| Safari on macOS, iOS, iPadOS | unmeasured | unmeasured | unmeasured |

A browser on Linux says little about the same browser elsewhere: on other systems, and on a machine
with a GPU, it can hand a codec to the system or the hardware. HEVC is where that matters most.

## How to read it

Each file is a 720p pattern with a steady tone, given to a `<video>` element as the original file,
which is how `beam-web` plays one the browser accepts. The entry is what came out:

| Entry | Meaning |
|---|---|
| plays | A picture and sound |
| no sound | A picture, and silence |
| no picture | Sound, and no picture |
| nothing | Neither |
| – | There is no such file: WebM holds only VP9 and AV1 with Opus, of these codecs |

A picture is pixels read back from the element that are not all one colour, and sound is a signal
reaching Web Audio. So *plays* does not say that the colours are right, that HDR was shown as HDR, or
that a longer or larger film keeps up. DTS is plain DTS; DTS-HD, Dolby Atmos and Dolby Vision were not
tried.

This is the browser alone. `beam-web` opens Matroska the browser refuses
([ADR-0025](architecture/decisions/ADR-0025-browser-matroska-playback.md)) and decodes DTS and AC-3
itself ([ADR-0027](architecture/decisions/ADR-0027-browser-audio-decoders-and-drawn-subtitles.md)), so
more plays in Beam than the tables show.

Under each browser is where its answers to `canPlayType`, `MediaSource.isTypeSupported` and
`MediaCapabilities.decodingInfo` differ from what it then did. `beam-web` chooses a source by those
answers, and asks about the types `scripts/browser-matrix/cases.mjs` names. Every answer is in
`scripts/browser-matrix/results/`, among them what the browser says of each Matroska file repackaged
as MP4 (`repackaged`).

## Measuring again

`mise run browser:matrix` builds a container with the releases of Chrome and Firefox that
`scripts/browser-matrix/Containerfile` names, plays every file in both, and rewrites the results below.
It needs podman or Docker on an x86-64 machine. To measure newer releases, change the versions and
checksums there.

For any other browser, run `mise run browser:matrix serve` and open the address it prints on that
device, with a name for the result: `http://<this machine>:8139/?name=safari-macos`. Press **Start** and
keep the page in front until it says it is done. Its result is saved and its tables added below; update
the table at the top by hand, and say there which device it was and whether it decodes in hardware,
which the page cannot tell. A browser gives `decodingInfo` only to a secure page, so over plain HTTP from another
machine that answer is missing.

## Results

<!-- begin: written by scripts/browser-matrix/report.mjs -->

### Google Chrome 159.0.8154.112

Debian GNU/Linux 13 (trixie), in a container (x64); GPU: none; system libavcodec 7:7.1.6-0+deb13u1; measured 2027-01-02; `Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/159.0.0.0 Safari/537.36`.

| Container | Video | AAC | Opus | FLAC | AC-3 | E-AC-3 | DTS | TrueHD |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| MP4 | H.264 | plays | plays | plays | no sound | no sound | no sound | no sound |
| MP4 | HEVC | no picture | no picture | no picture | nothing | nothing | nothing | nothing |
| MP4 | VP9 | plays | plays | plays | no sound | no sound | no sound | no sound |
| MP4 | AV1 | plays | plays | plays | no sound | no sound | no sound | no sound |
| MKV | H.264 | plays | plays | plays | no sound | no sound | no sound | no sound |
| MKV | HEVC | no picture | no picture | no picture | nothing | nothing | nothing | nothing |
| MKV | VP9 | plays | plays | plays | no sound | no sound | no sound | no sound |
| MKV | AV1 | plays | plays | plays | no sound | no sound | no sound | no sound |
| WebM | VP9 | – | plays | – | – | – | – | – |
| WebM | AV1 | – | plays | – | – | – | – | – |

10-bit and HDR, with AAC in MP4 and MKV and Opus in WebM:

| Video | MP4 | MKV | WebM |
| --- | --- | --- | --- |
| H.264, 10-bit | plays | plays | – |
| HEVC, 10-bit | no picture | no picture | – |
| HEVC, HDR10 | no picture | no picture | – |
| HEVC, HLG | no picture | no picture | – |
| VP9, 10-bit | plays | plays | plays |
| VP9, HDR10 | plays | plays | plays |
| VP9, HLG | plays | plays | plays |
| AV1, 10-bit | plays | plays | plays |
| AV1, HDR10 | plays | plays | plays |
| AV1, HLG | plays | plays | plays |

Where its answers and its playback differ:

- **`canPlayType` or `isTypeSupported` accepts it, and it does not play:** none.
- **Both refuse it, and it plays:** none.
- **`decodingInfo` says supported, and it does not play:** none.
- **`decodingInfo` says unsupported, and it plays:** none.
- **`decodingInfo` refuses the question:** none.

<!-- end: written by scripts/browser-matrix/report.mjs -->
