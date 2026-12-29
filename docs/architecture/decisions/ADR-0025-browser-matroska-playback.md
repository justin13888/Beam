# ADR-0025: The browser plays Matroska through the shared demuxer, repackaged as fragmented MP4

## Status

Accepted. Applies [ADR-0004](ADR-0004-never-transcode.md) and extends
[ADR-0012](ADR-0012-native-client-rust-core.md): the core's demuxer is now a crate of its own.
Settles [#641](https://github.com/justin13888/beam/issues/641).

## Context

Most libraries are largely Matroska. A browser opens WebM at best, so `beam-web` refused files whose
H.264 and AAC the same browser decodes from an MP4, and it could neither offer a choice of audio
track nor show a subtitle stored in the file. The server does not remux (ADR-0004).

`beam-client-core` already had a Matroska demuxer, for the Apple client
([ADR-0013](ADR-0013-apple-client-two-engines.md)). The core cannot be built for a browser: it owns
an HTTP client, a Tokio runtime and a TLS stack.

## Decision

**The demuxer moves into `beam-demux`, a crate with no networking, clock or files, which
`beam-client-core` links and `beam-web` runs as WebAssembly. In the browser it repackages the file as
fragmented MP4, which the page feeds to its media element through Media Source Extensions.** The
samples are copied, never decoded. The server's part is unchanged: it answers byte ranges of the
original file.

```
stream endpoint --ranges--> worker: rangeReader.ts -> beam_demux.wasm
                                                          | fMP4 segments, caption text
page: playback.ts <---------------------------------------+
        `-> MediaSource -> the player's own <video>
```

A file the browser opens itself never takes this path. `playback-capability.ts` asks about the file
as it is first, and only for a refused Matroska file asks `MediaSource.isTypeSupported` about the MP4
it would become. The worker and the module are downloaded when such a file is opened.

### Decision log

- **D641-1 -- a crate, not a feature of the core.** The core re-declares the crate's types to UniFFI
  (`#[uniffi::remote(...)]`), so the Kotlin and Swift declarations did not change. Rejected: a feature
  flag that strips the core down, which every new dependency of the core could break; a demuxer in
  TypeScript, a second parser to keep in step.
- **D641-2 -- the module's interface is written by hand** (`beam-demux/src/wasm.rs`): one import that
  reads bytes, eight calls, and JSON for descriptions. Rejected: `wasm-bindgen`, whose generated
  JavaScript and version-matched command-line tool cost more than an interface this small.
- **D641-3 -- reads are synchronous requests in a dedicated worker.** The parser asks for bytes and
  needs them before it goes on. A worker may wait on `XMLHttpRequest`; the page is not held up. A
  request cannot be called off, so each is sized to take about half a second. *Since
  [#695](https://github.com/justin13888/beam/issues/695) these are the fallback; see D695-1.* Rejected:
  `SharedArrayBuffer`, which needs cross-origin isolation headers; an asynchronous parser, a rewrite
  of the one the native clients rely on.
- **D641-4 -- the MP4 is written here** (`beam-demux/src/fmp4`), for H.264, HEVC, VP9, AV1, AAC,
  Opus, FLAC, MP3, AC-3 and E-AC-3. Matroska stores only presentation times, which are written
  unchanged. Decode times are the same times in ascending order, so composition offsets can be
  negative, as CMAF's `cmf2` allows. FFmpeg shows such a file late by the largest of them; a browser
  does not.
- **D641-5 -- one stretch is buffered, thirty seconds each way.** A seek outside it empties the
  buffers and starts at the keyframe before. This is what bounds memory on a long film.
- **D641-6 -- the file's index is trusted only where it checks out.** A seek goes to the keyframe the
  index names, and falls back to searching backwards when there is no keyframe there. The native
  clients seek this way now too. It relies on `matroska-demuxer` 0.8.3: earlier releases resolved
  some index entries against the wrong cluster.
- **D641-7 -- audio is a menu beside the version menu.** Vidstack's own lists what the media element
  reports, and one fed by Media Source Extensions reports one track. Tracks that cannot play are
  listed, disabled, with the reason, and picture subtitles are named under the player.
- **D641-8 -- the policy gains two entries.** `script-src 'wasm-unsafe-eval'` admits compiling
  WebAssembly and nothing else: `eval` and inline script stay refused. `media-src blob:` admits a
  Media Source, which only the page's own script can make. `vite preview` serves the image's policy,
  read from `beam-web/Caddyfile`, so the browser tests run under the one that ships.
- **D641-9 -- the image builds the module itself**, in a Rust stage that runs the script
  `mise run demux:wasm` runs. The module is gitignored, and `compose up` on a fresh clone has to work
  with only a container runtime. Rejected: taking it from the build context, which would add mise and
  a Rust toolchain to the install steps; committing the module, a binary no review can read.
- **D641-10 -- no software decoders.** *Replaced by
  [ADR-0027](ADR-0027-browser-audio-decoders-and-drawn-subtitles.md), which adds DTS and AC-3.* DTS, TrueHD, and AC-3 where the browser lacks it stay
  unplayable, and are reported so. Decoders would be a larger download and raise a licensing question.
- **D641-11 -- a hole in a track is filled.** A gap in one buffer stops playback, so a commentary that
  ends before the film would stop the film. Sound is followed by silent frames in its own codec, one
  after another: a decoder gives only as much sound as a frame holds, so one frame said to last longer
  leaves the browser waiting. AC-3, E-AC-3 and AAC with a channel map of its own have no simple silent
  frame and repeat the track's first, which is audible where the track does not begin silent. A picture
  is held by making its last frame last.
- **D695-1 -- while the demuxer reads straight on, what it will want is asked for ahead of it.** One
  request at a time left the link idle for a round trip after each. Now a `fetch` asks for what the
  connection delivers in about half a second, the demuxer is given its bytes as they arrive, and the
  next is made when half of it is still to come, so two are under way at most and 8 MiB is the most
  held. The parser is unchanged: between its steps the worker waits for about as many bytes as a step
  has been reading, and whatever is missing is still read synchronously, which is also what reports a
  failure. A seek calls the requests off. Measured on the
  [long-distance bench](../../testing.md#the-matroska-reader): stalls went from two in each play to
  none on a line to another continent and on a mobile one, over HTTP/2 and HTTP/1.1. Rejected, each by
  the same bench: three requests at once, which share the connection, so that the bytes wanted first
  came last, and over HTTP/2 stalls did not fall (on a busier host, so less certain); and requests of
  4 MiB, which stalled as little but made a seek up to twice as slow, because what a proxy has already
  sent still arrives after the request is called off.

## Consequences

- H.264, VP9 and AV1 in Matroska play wherever Media Source Extensions do, with the file's own audio
  tracks and text subtitles.
- `beam-demux` has to keep building for `wasm32-unknown-unknown`: `mise run check:demux-wasm`, in
  `ci` and in CI's `demux-wasm` job.
- Building `beam-web` outside its image needs the Rust toolchain, with the target
  `rust-toolchain.toml` names. Building the image takes longer by one small crate.
- ASS subtitles lose their styling and position: only the text, italics, bold and underline
  survive into WebVTT. (Since
  [ADR-0027](ADR-0027-browser-audio-decoders-and-drawn-subtitles.md) this is only the fallback.) A
  subtitle that began before the keyframe a seek lands on is not shown.
- Verified in Chromium on Linux only. Safari, Firefox and HEVC are unverified (`docs/testing.md`).
  A browser without Media Source Extensions, or with only iPhone's managed variety, is offered what
  it was before.
