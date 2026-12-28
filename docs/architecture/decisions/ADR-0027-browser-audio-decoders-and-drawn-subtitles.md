# ADR-0027: The browser decodes DTS and AC-3 itself, and draws styled and picture subtitles

## Status

Accepted. Extends [ADR-0025](ADR-0025-browser-matroska-playback.md) and replaces its D641-10. Applies
[ADR-0004](ADR-0004-never-transcode.md): all of it happens in the viewer's browser.
Settles [#709](https://github.com/justin13888/beam/issues/709).

## Context

`beam-web` repackages Matroska for the browser's own decoders (ADR-0025). Two things were still lost.
A file whose only sound is DTS, TrueHD or, in most browsers, AC-3 did not play. ASS subtitles lost
their styling, and PGS and VobSub, which are pictures, were not shown at all.

A decoder shipped to a browser is a copy given to every viewer, so each codec's licence and patent
position had to be clear first. A subtitle track is also a program of sorts, written by whoever made
the file: it chooses its fonts, sizes and effects.

## Decision

**Sound: DTS core and AC-3 are decoded in the demuxer's worker, by FFmpeg's decoders built as a
WebAssembly module of their own, and go on to the media element as FLAC. TrueHD and the DTS-HD
extensions are left out.**

**Subtitles: a track that is more than text is drawn on a canvas over the film by a second worker --
ASS by libass, as JASSUB builds it, and PGS and VobSub by a decoder of our own.**

```
demuxer's worker: beam_demux.wasm -- DTS or AC-3 frames --> beam_audio.wasm
                        ^------------------ samples --------------'
                        `-- FLAC in fMP4 --> MediaSource --> <video>
                        `-- subtitle packets --> page --> subtitleWorker.ts --> <canvas>
```

Each part is downloaded only when a track that needs it is played or shown.

### Which codecs

This is an engineering record of what was found in public sources, not legal advice.

| Codec | Decision | Why |
|---|---|---|
| AC-3 | Shipped | The last patent expired on 20 March 2017, and Dolby's own filings put the end of the set at 2017. A [2026 review](https://jbkempf.com/blog/2026/multimedia-patents-dolby/) found none in force in the places it checked. |
| DTS core | Shipped | [DTS's patent page](https://dts.com/patents-legacy/) lists four US patents for plain DTS (5,956,674; 5,974,380; 5,978,762; 6,487,535), one European and five Chinese, all with priority of December 1995. The US ones have expired, and twenty years from filing has passed for the rest. |
| DTS-HD (lossless, high resolution, Express) | Left out | The same page lists later patents for it, and their position outside the US could not be established. A DTS-HD track that has a core plays its core. |
| TrueHD | Left out | The review above says only that it appears to be free, without Atmos, in the US, Europe and Japan, and names a Malaysian patent that may run to October 2028. That is not clear. |
| E-AC-3 | Left out | Not asked for. The same review names patents on parts of it running to 2027 and, in Brazil, 2029. |

FFmpeg is LGPL-2.1-or-later. The module is built from the unmodified 9.1 release, with only these two
decoders. JASSUB is LGPL-2.1-or-later with permissive parts. Both are compatible with Beam's
AGPL-3.0-only. Their licences are in the bundle under `licenses/`, with those of the libraries compiled
into JASSUB and of the Liberation Sans it falls back to. JASSUB's package has only its own, so
`beam-web/src/lib/matroska/jassub.LICENSE` collects the rest from its sources; the build fails when
that file is for another release than the one installed.

### Decision log

- **D709-1 -- decoded sound goes on as FLAC through Media Source Extensions.** The media element
  then keeps it in step through seeks, pauses and changes of speed, as it does any other track.
  Rejected: Web Audio, a second clock to hold against the picture's.
- **D709-2 -- FFmpeg's decoders, as a module of their own.** Rejected: decoders in Rust, for which
  there is no complete DTS one; FFmpeg inside `beam-demux`, which every Matroska file downloads.
- **D709-3 -- the lossless and Express decoders of DTS are not linked.** `scripts/audio-wasm.c` puts
  stubs in their place. The smaller extensions (XCH, XXCH, X96, XBR) share a source file with the
  core, so their code is in the module; the decoder is opened with `core_only` and never runs it.
- **D709-4 -- a track the browser decodes is preferred,** in the same language and not a commentary.
  The viewer's own pick is followed whatever it is. While the page decodes, it says that this may use
  more battery.
- **D709-5 -- output is stereo or 5.1, 16-bit.** Those are what the FLAC mapping and every browser
  agree on.
- **D709-6 -- JASSUB's renderer runs inside our worker, not its own.** That is what lets its memory be
  capped (512 MiB), local and online fonts be turned off, and its files be served from our own origin.
  The Content-Security-Policy did not change.
- **D709-7 -- PGS and VobSub are decoded in TypeScript** (`pictures.ts`). Both are run-length coding,
  a few hundred lines. Rejected: FFmpeg's decoders, another module for less work.
- **D709-8 -- hostile subtitles are contained, not trusted.** At most 64 fonts, 32 MiB each and 64 MiB
  in all; pictures are bounded by their pixel count, compressed subtitles by what they inflate to. The
  page keeps 64 MiB of subtitles at most, and the worker 64 MiB of pictures; both let the oldest go. The
  film never waits for a frame. A worker that fails, takes ten seconds over a frame, or has fallen
  128 MiB of subtitles behind, is stopped:
  ASS goes back to plain text, and pictures are named as not shown.

## Consequences

- Building `beam-web` outside its image needs the wasi-sdk, which `mise run audio:wasm` fetches, and
  FFmpeg's source. The image builds the module in a stage of its own.
- FFmpeg is now pinned in one more place; `mise run check:ffmpeg-version` holds it to the others.
- A file with only TrueHD, or only DTS-HD without a core, still does not play in the browser.
- ASS is only styled inside a Matroska file the page repackages. A subtitle file beside the video is
  still text ([ADR-0020](ADR-0020-text-subtitle-delivery.md)).
- As with text, a subtitle that began before the keyframe a seek lands on is not shown until the next.
  Pictures read before such a seek are forgotten, since what would have taken them away may lie in the
  part passed over.
- Up to 200 frames of a track are tried for one that decodes. Where none does, the film plays on with
  another track or without sound, and the page says why.
- Verified in Chromium on Linux only. Safari, Firefox, phones, tablets and any effect on battery are
  untested (`docs/testing.md`).
- Revisit TrueHD after October 2028, or on a clearer source.
