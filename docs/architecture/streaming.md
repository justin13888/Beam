# Streaming & Delivery

`beam-server` never transcodes, remuxes, or re-encodes media at request time — it serves the bytes
of whichever file the request resolves to, and nothing else. There is no ffmpeg anywhere in the
request path. ffmpeg is confined to `beam-index` and runs only in the background, never to answer
a request: metadata probing at index time, which populates `media_streams`; decoding one keyframe
per tile for the scrub-preview (trickplay) sheets; and decoding the opening and ending audio of
episodes for skip-marker detection. None of it writes a media file a client is served. See [ADR-0004](decisions/ADR-0004-never-transcode.md) for
the rationale and accepted trade-offs. Adaptive-bitrate streaming (HLS/DASH) is not deferred, it is
rejected — see [ADR-0014](decisions/ADR-0014-adaptive-streaming-rejected.md), which also records the
client-side work that answers the compatibility and bandwidth problems ABR would have been reached
for.

## The three delivery scenarios

Every media request resolves to exactly one of these; the API surface and client UI are organized
around them.

| Scenario | Trigger | Endpoint | Behavior |
|---|---|---|---|
| (a) Full download | User explicitly requests a file for offline use | `GET /v1/files/{fileId}/download` | Streams the file as-is with `Content-Disposition: attachment; filename="…"` (sanitized original name). Range-capable, so downloads are resumable. |
| (b) Direct-play streaming (the default) | User presses play | `GET /v1/files/{fileId}/stream` | Serves byte ranges inline as the player (Vidstack in `beam-web`) seeks/buffers; the browser's native decoding handles the source container/codec, or, for a Matroska file it cannot open, only the codec ([below](#matroska-in-the-browser)). |
| (c) Source-quality selection | User (or client, on observed network conditions) picks a different existing version of the title | Same `/stream` endpoint, different `fileId` | A full direct-play against a smaller file that already exists on disk — never a server-generated bitrate. |

For (c): a logical title (`movie_entries` row or `episodes` row) can have multiple `files` rows —
e.g. a 1080p remux and a separately indexed 480p re-encode. `GET /v1/media/{id}/sources` exposes
the available versions with size, container, duration, edition, and every video, audio and
subtitle track by stream index with FFmpeg's own codec name (`h264`, `hevc`, `eac3`, `truehd`,
`subrip`, `hdmv_pgs_subtitle`), plus each file's `stream_url` and `download_url`. It lists them
primary first -- the default edition, then the tallest picture, the highest video bit rate, the
largest file -- ranked when read rather than stored, and marks that one `is_primary`; the detail
route's `file_id` is the same file ([#189](https://github.com/justin13888/beam/issues/189)).
Selecting one is just a request against that file's own `/stream` endpoint.

A movie split across files (`Movie (2019) - CD1.avi`, `- CD2.avi`,
[#233](https://github.com/justin13888/beam/issues/233)) is one source, not one per file: the parts
of one edition in one folder, listed in part order in the source's `parts`, each with its own
`stream_url`. The contract a client is expected to follow is to play them as a playlist --
Android's ExoPlayer as consecutive `MediaItem`s, a browser by moving to the next part's stream when
one ends. The web player does so ([#138](https://github.com/justin13888/beam/issues/138)): it moves
to the next part's stream when one ends, reports each part's position against that part's file, and
resumes the part the title's watch state names. The Android app does the same: its player loads
every part as one `MediaItem` each, moves on to the next as one ends, and starts at the part the
title's watch state names. Either way every request is still a direct play of one file: the server
never concatenates or remuxes parts, which would be the transcoding ADR-0004 rules out. Watch
state is kept per title ([#188](https://github.com/justin13888/beam/issues/188)) with the file last
played, so a multi-part movie is one continue-watching row, and resuming it resumes the part that
was playing at the position within that part. A report's position is held to the reported part's
own duration, and only its last part can mark the movie played: 95% of an earlier part records the
position and marks nothing, since that part's end is only where the next one starts.

A browser cannot link `beam-client-core`, so the web player's rules are TypeScript counterparts of
the core's, each tested against the core module's own cases
([#638](https://github.com/justin13888/beam/issues/638)). They live in `beam-web/src/lib`:

- **Where playback starts** (`playbackResume.ts`). The title's stored state, from the title's own
  document, names the file and position; from 95% of a file that ends the title, Play starts it
  again. A cached document is asked for again, and the player waits for the answer before trusting
  or reporting any position. Changing version keeps the moment, converted through both versions'
  parts laid end to end; one changed, or tried again, before the answer resumes where the answer
  says.
- **Reporting** (`progressQueue.ts`, `progressReporter.ts`). A position goes out every fifteen
  seconds of playback, at once on a pause, a seek or the end, and with `keepalive` when the page is
  hidden or closed. Each is held in the browser's storage under the user's id until the server
  answers, and retried with the core's backoff and limits. The queue holds one position per
  *title*, not per file as the core's does, because the server does: an unsent position in part 1
  must not be retried over the one since sent for part 2. Before a retry the client checks that the
  session is still that user's and that the server's `last_played_at` for the title has not moved
  on, and drops the position if it has. A sign-out sends the last position, then stops.
- **Failures** (`playbackFailure.ts`). The media element reports a lost connection, an expired
  session, a missing file and an unsupported one much alike, so the client asks for the stream's
  headers and judges by the answer first.

A DVD or Blu-ray folder rip ([#234](https://github.com/justin13888/beam/issues/234), FR-222) is a
source of its film the same way: its `parts` are the stream files the disc's main title plays --
the main title set's VOBs, or the main playlist's `.m2ts` clips -- and its `disc_structure` is `dvd`
or `blu_ray`. The discs of a set of one film (`Disc 1`, `Disc 2`, ... side by side, decision
D234-7) are one source whose parts run through each disc's main title in disc order; a set of a
DVD and a Blu-ray has no `disc_structure`, since no one kind describes it (decision D234-12). They are
served as they are, like any file. Whether they play is the client's to say
([ADR-0014](decisions/ADR-0014-adaptive-streaming-rejected.md)): a VOB is an MPEG program stream
(`container_format` `mpeg`), usually MPEG-2 video with AC-3 or MPEG audio, which no browser and not
the Android app's ExoPlayer container list open, so the Android app's capability check lists the
source as not directly playable with its reason. The web player
([#138](https://github.com/justin13888/beam/issues/138), `beam-web/src/lib/playback-capability.ts`)
lists any source with a `disc_structure`, and any transport stream, as unplayable in a browser
without asking the browser, and judges every other source by `canPlayType` and
`MediaSource.isTypeSupported` on its container and codecs; it plays the first playable source in the
order above, keeps the others in its picker with their reasons, and says so when none plays. Where
the browser has `MediaCapabilities.decodingInfo`
([#316](https://github.com/justin13888/beam/issues/316)), the first playable source it reports as
both smooth and power-efficient is preferred to the rest -- the browser's analogue of the Android
app's hardware-before-software pool -- without rejecting any source on those flags; the answer is
asynchronous, so the choice is refined when it arrives unless playback has already begun, and a
pick that decodes in software here says so. A Blu-ray clip is a BDAV transport stream
(`mpegts`, each packet carrying a 4-byte timestamp): the Android app's container list admits
`mpegts`, so its capability check judges the clip by its codecs -- often refusing its DTS or TrueHD
audio -- though ExoPlayer has not been verified to demux BDAV's timestamped packets, which a client
may use `disc_structure` to decide. The server never remuxes a disc into something a
client can open; an operator who wants one playable everywhere remuxes it to a single file. Sources
accept a movie id or an episode id; a show id is rejected with 400, since shows have no files of
their own. Episode sources landed in
[#102](https://github.com/justin13888/beam/pull/102), closing
[#68](https://github.com/justin13888/beam/issues/68). If an operator wants a low-bandwidth option,
they place a second, smaller rip in the library and let it get indexed — Beam does not create it.

That instruction holds for television too. The indexer find-or-creates an episode by
`(season_id, episode_number)` (`ShowRepository::find_or_create_episode`, an atomic
`INSERT ... ON CONFLICT DO NOTHING` on `idx_episodes_unique`), so a second file for an episode
attaches to the existing row as another source rather than failing the scan -- closed by
[#142](https://github.com/justin13888/beam/issues/142), the condition
[ADR-0014](decisions/ADR-0014-adaptive-streaming-rejected.md) set for the no-adaptive-streaming
decision. The existing episode is never written on that path: its title and runtime stay those the
first file (or enrichment) set.

The Android app ([#141](https://github.com/justin13888/beam/issues/141)) and the web player
([#638](https://github.com/justin13888/beam/issues/638)) switch on observed network conditions.
`beam-client-core` decides both halves so another native client inherits the same rule, and the web
player mirrors them (`beam-web/src/lib/rebuffer.ts`, and `selectDowngrade` in
`playback-capability.ts`):

- **When.** `RebufferDetector` (`capability/rebuffer.rs`) judges rebuffering *sustained* at three
  mid-playback stalls starting within a minute, or fifteen seconds stalled within one, whether in
  one stall or several. A single short stall is noise and never trips it. The player reports only
  stalls while the viewer is playing: the buffering that starts a file, follows a seek, or follows a
  switch is the player filling an empty buffer on purpose and is not counted. The verdict holds
  until a different file starts.
  A stall that was not the link's fault does not count: `stall_cause` blames the device when six
  seconds of film were waiting to be shown, and an outage when the server did not answer. A smaller
  file helps with neither.
- **To what.** `select_downgrade` (`capability/select.rs`) takes every source lighter than the one
  playing -- by video bit rate where both declare one, by size otherwise -- and ranks them with
  `QualityPolicy::MatchScreen` through `select_source`, so the fallback goes through
  `playability()` like any other choice: a smaller file the device cannot decode is never a
  fallback, and with nothing smaller that plays, playback stays on the current file. It is the
  best lighter file rather than the smallest, so a step costs as little picture as it can; if the
  connection still cannot keep up, the next verdict steps down again.
- **How.** The player resumes the new file at the current position and shows the viewer what
  happened ("Switched to 720p because playback kept stalling") with an Undo. The switch is visible
  by design: a silent one would be pretending to be ABR. Undo returns to the original file and
  pins it, and a source the viewer switches to in the player is pinned too: a pinned source is
  never downgraded. The next episode starts unpinned. On Android, a file picked on the detail
  screen before playback is not yet carried into the player as a pin
  ([#291](https://github.com/justin13888/beam/issues/291)), so until then it is downgraded like a
  default, and its Undo pins it. On the web the picker is the player's own, so a pick always pins;
  a file named only by a link does not.

### Choosing by link speed

The switch above comes after the viewer has waited. Where a title has more than one version that plays,
a client also times the link before the first film, so that it need not
([#695](https://github.com/justin13888/beam/issues/695)). The rules are `beam-client-core`'s
(`capability/link_speed.rs`, `select_source`), mirrored in `beam-web/src/lib/linkSpeed.ts`:

- **Timing it.** `GET /v1/link-probe` sends random bytes, which nothing on the way can compress. A
  client asks for 256 KiB, then 1 MiB, then 2.5 MiB, until one answer has taken 0.4 seconds to arrive,
  and stops after two and a half seconds in any case. So a slow link is asked for little: bytes a proxy
  has already sent cannot be called back, and the film waits behind them. The first half of the time is
  left out, in which a connection is still getting up to speed. The answer is kept in memory,
  for that server and that network. A first play goes by it for ten minutes and then times the link
  again; the next episode, during which nothing is timed, goes by it for twelve hours.
- **Using it.** A version needs its average rate and a quarter more. The best one that the link carries
  is started, and where it carries none, the lightest. A version whose needs are not known is taken to
  fit. A version the viewer picked is never replaced.
- **Saying so.** The picker shows what each version needs and what was measured, and says when none
  fits. Every version stays there to be picked.
- **Not at the viewer's cost.** Nothing is measured on a metered connection until the viewer presses the
  button that says what it uses, and nothing is measured during a film. A browser that does not say
  whether its connection is metered (Firefox and Safari) is measured like any other.
- **What it misses.** A link that slows down during an evening of episodes is not timed again: the next
  one starts by the old speed, and the switch above is what corrects it.

### When the connection drops

A read that fails is tried again after one, two, four and then every eight seconds
(`capability/recovery.rs`, mirrored in `beam-web/src/lib/playbackRecovery.ts`). While there is film left
to play the viewer is not told. After that the player says it is reconnecting, and after a minute it
stops, says whether the server was silent or answering with errors, and offers to try again. The
position is kept throughout. A network that comes back is tried at once. `401`, `403` and `404` are
answers, and are never asked for again. A wait of five seconds that no failed read explains is put to the
server, since one that is gone often says nothing at all.

*Copy report* on the failure notice copies what a bug report needs: codecs, sizes, speeds, stalls and
their causes, and the reason it stopped. It holds no title, address or credential.

### How far ahead a player reads

`capability/buffering.rs` (web: `lib/buffering.ts`) sets one goal: sixty seconds, or twenty on a metered
connection, and never more than a quarter of the memory the app may use, between 16 and 128 MiB. The
bound in bytes is what holds for a film of a high rate. Media3, the Apple players and the browser's
Matroska path follow it; for a file the browser opens itself, the browser decides. The figures are in
[testing](../testing.md#player-buffers).

### The next episode

Two minutes from the end the player asks for the next episode's sources and chooses one, and once this
episode is wholly read, it reads the first 4 MiB of that one (`capability/preload.rs`, web: `lib/preload.ts`). It does nothing on a metered
connection, with autoplay off, or while this episode is struggling, and drops what it began when the
viewer goes back or dismisses the offer. Preparing an episode reports no progress and starts nothing.
Android keeps those bytes on disk under the file's URL and size, so that a file replaced at the same
path, which keeps its URL, does not start with the old one's.

### Watching together

In a room ([ADR-0028](decisions/ADR-0028-watch-together.md)) each viewer still streams a file of their own,
chosen as above, and may be on another version than the others. Only a position is shared, measured
from the start of the title. The web player follows it (`lib/watchTogether.ts`): 5% faster or slower while it is
up to a second away, and a seek beyond that, so two viewers in step are at most **one second** apart. While
somebody's film stops to load the others wait, for 30 seconds at most, unless the host chose to carry on.

Each version of a title is taken to hold the same film from the same start. One with a longer opening, or
a part whose length is not known, plays beside the others at the wrong moment.

### What the server counts

"Observed network conditions" in (c) are now something a server can count. With playback telemetry
enabled (FR-511, [ADR-0019](decisions/ADR-0019-telemetry-posture.md)), clients report mid-stream
rebuffers with their duration and every source switch, manual or automatic, to
`POST /v1/telemetry/playback`; the server keeps daily counts by client kind, container, codec,
resolution class and bitrate class, and an admin reads them at `GET /v1/admin/telemetry/playback`.
Start failures are counted the same way, by reason. That is the evidence
[ADR-0014](decisions/ADR-0014-adaptive-streaming-rejected.md) asks for before constrained-bandwidth
or compatibility behaviour is judged insufficient. The server half landed with
[#143](https://github.com/justin13888/beam/issues/143); the emitter is `beam-client-core`'s
`telemetry` module ([#222](https://github.com/justin13888/beam/issues/222)), which batches at most 50
events to a request, stops for the session on `409`, and drops a batch the server refuses. The
Android player reports through it today, and the web player through a counterpart with the same rules
(`beam-web/src/lib/playbackTelemetry.ts`), which flushes on a pause, at the end and as the page is
hidden or closed; the Apple players report through the core. A title whose every source the browser refuses is
reported once, as a preflight failure of its primary source.

Both endpoints authenticate via the session cookie like every other request; no tokens in URLs (see
`security.md`).

## Matroska in the browser

Where a browser refuses a Matroska file, `beam-web` gives its media element the same file as
fragmented MP4 ([ADR-0025](decisions/ADR-0025-browser-matroska-playback.md)). The picture is never decoded by the
page, and nothing changes at the server, which answers byte ranges of the original file:

1. `judgeSource` (`beam-web/src/lib/playback-capability.ts`) finds that the browser refuses the file
   but accepts its video, and one of its audio tracks, as MP4 through Media Source Extensions.
2. A worker (`beam-web/src/lib/matroska/worker.ts`) reads the file over range requests, from 128 KiB
   to 4 MiB each, and while it reads straight on asks for the next before the last has ended, up to
   8 MiB ahead of the demuxer. A seek calls those off. It runs `beam-demux`, the demuxer the native clients use, as WebAssembly. The
   worker and the module are downloaded only now.
3. `MatroskaPlayback` (`playback.ts`) appends the segments to one buffer per track. It keeps thirty
   seconds behind the viewer and [sixty ahead](#how-far-ahead-a-player-reads), and less when the browser says its buffer is full. A
   seek outside that starts again at the keyframe before it.

The player is the same one, so progress, resuming, downgrades and failure notices work as for any
file. The viewer also gets what a browser does not offer by itself:

- **Audio.** Every track, in a menu. One the browser cannot decode (TrueHD, some E-AC-3) is
  listed, disabled, with the reason, unless it is DTS or AC-3: those `beam-web` decodes itself, in the
  same worker, and passes on as FLAC, so the media element keeps them in step. The page says when it
  does, because it can use more battery. Of a DTS-HD track the core is played. Playback starts on the track the server chose for the viewer
  (`default_audio_track_index`), or on the nearest that plays: the same language, then any.
  A track the browser decodes itself comes before one the page has to, in the same language and never
  a commentary.
- **Subtitles inside the file.** SubRip and WebVTT are written by the player. ASS, with the file's own
  fonts, PGS and VobSub are drawn on a canvas over the film by a second worker (`subtitleWorker.ts`),
  downloaded when such a track is chosen. The film never waits for it. If it fails, or is stuck for
  ten seconds, it is stopped: ASS goes on as plain text, and pictures are named under the player as
  not shown. DVB subtitles are not supported.
- **Tracks the demuxer cannot read**, such as ones stored compressed or encrypted. The server lists
  them by codec alone, so this is known once the file is open: the subtitles leave the captions menu
  and are named under the player, and the audio is disabled in its menu, each with the reason.

A read that fails is [tried again](#when-the-connection-drops). So is a worker whose script does not
load, each time as a new worker. The viewer is told once what was already read has played, so a damaged file plays up to the damage. A truncated one
whose index was at its end, where most writers put it, is refused at once.

Which codecs are decoded, why the others are not, and the limits on subtitles are in
[ADR-0027](decisions/ADR-0027-browser-audio-decoders-and-drawn-subtitles.md).

## Range requests and caching

The correctness bar is standard HTTP semantics (RFC 9110), not media semantics. Both endpoints
build their response with Kynos's `Served` range engine (`beam-server/src/routes/stream.rs`):

- `Accept-Ranges: bytes` is advertised on every `200` and `206`.
- `Range: bytes=start-end` (including open-ended `bytes=N-` and suffix `bytes=-N` forms) returns
  `206 Partial Content` with `Content-Range`; an end past end-of-file is clamped to it. A range
  set of several specs is answered with its first satisfiable one, as one `206` -- never
  `multipart/byteranges`. A `Range` header that cannot be used (malformed, an unknown unit, more
  than eight specs) is ignored, as RFC 9110 section 14.2 requires, and the full body is sent with
  `200`; there is no `400` for a bad `Range`. A range starting past end-of-file returns
  `416 Range Not Satisfiable`. Requests without a `Range` header get `200` with the full body.
- `HEAD` is served on both endpoints as its own operation and answers with the same status and
  fields as the `GET` would -- `Content-Length`, `Content-Type`, the validators and, for a
  download, `Content-Disposition` -- without reading a byte of the file, so a player can size the
  stream before it starts.
- `Content-Type` comes from `files.mime_type`, which the indexer derives from the probed container
  when it indexes the file; a file with none is served as `application/octet-stream`.
  `Content-Length` always reflects the bytes actually being sent.
- Responses carry `Cache-Control: private, max-age=3600` -- private because whether a file is
  served at all depends on who asks (per-user access, issue #263), so a shared cache must never
  answer one viewer with what it stored for another -- with `Last-Modified` from the file's
  modification time and a strong `ETag` built from that modification time and the file's length.
  The previous size-only tag collided for any two files of the same size; a file rewritten in
  place changes its modification time and so its tag.
- Conditional requests are honoured against those validators. A matching `If-None-Match`, or an
  `If-Modified-Since` the file is not newer than, is answered `304 Not Modified` with no body. An
  `If-Range` that no longer matches the file makes the server ignore the `Range` and send the full
  body with `200`, so a resumed download never splices bytes of a changed file. A failing
  `If-Match` or `If-Unmodified-Since` is `412 Precondition Failed`. Separately, a changed file is
  caught by the indexer's `mtime`/`hash_xxh3` change detection (see `data-model.md`).

## Upload limits

Off by default. `BEAM_UPLOAD_LIMIT_KBPS`, `BEAM_UPLOAD_LIMIT_PER_USER_KBPS` or
`PUT /v1/admin/upload-limits` set how fast file bytes leave the server
(`beam-server/src/services/bandwidth.rs`). Kynos reads a response 64 KiB at a time, and under a limit
each of those pieces waits for its turn before it is read:

- **The limits are token buckets**, one for the server and one for each user, holding a tenth of a
  second. A piece may put a bucket in debt, and nothing more goes until that is paid, so the average
  holds whatever the size of a piece.
- **Playback goes first.** A download's piece is sent only while no playback that could be sent is
  waiting. A player stops asking once its buffer is full, which is when downloads run. Where playback
  alone wants more than the limit, downloads stop, and a client or proxy may give up on one; it resumes
  by range.
- **Users take equal turns** by bytes (start-time fair queueing over users, not responses), so opening
  more connections gains nothing. A user below their share leaves the rest to the others.
- **A change holds at the next piece** of every running response. An administrator's limits are stored,
  and replace the configured ones until cleared.

A media grant counts against the user who asked for it. A request is exempt only when it certainly
comes from a network in `BEAM_UPLOAD_EXEMPT_NETWORKS`; everything uncertain is remote. Limits count
file bytes alone, not artwork, subtitles, the API, or what TLS and TCP add, which is why the limit
belongs a little under the line's real speed. They are kept in memory by the one server process
(ADR-0018), and a server with no limit asks one atomic flag for each piece.

## Subtitles

Subtitles are never burned in or composited server-side, and a subtitle stream inside a video is
never extracted: it is listed on its source with its stream index, codec, flags and `is_text`, for
the client to read from the stream it is already playing. The text subtitle files beside a video
-- indexed as `sidecar_subtitles` rows of it (issue #184, see `data-model.md`) -- are listed after
the embedded tracks, and served read-only
([ADR-0020](decisions/ADR-0020-text-subtitle-delivery.md)):

| Endpoint | Serves |
|---|---|
| `GET /v1/files/{fileId}/subtitles/{subtitleId}` | The file as stored, with its format's content type (`application/x-subrip`, `text/vtt`, `text/x-ass`, `text/x-ssa`), Range-capable through the same byte source and validator as file delivery. |
| `GET /v1/files/{fileId}/subtitles/{subtitleId}/webvtt` | A SubRip file converted to WebVTT, or a WebVTT file normalised to UTF-8 with LF line ends, as `text/vtt; charset=utf-8`, for a browser's `<track>`. Produced per request from the file on disk and never stored; its `ETag` derives from the file's modification time and length and the converter's revision. ASS, SSA and any file over 8 MiB are `404` `subtitle-rendition-unavailable`: fetch the track's `url` instead. |

A track offers the second exactly when it carries a `webvtt_url`. A subtitle id is only valid
beside the video whose sources listed it, and a subtitle of a video missing from disk is not
served. Both open the file beneath its library root with no symbolic link followed at the file or
any folder above it, and only as a regular file, and serve it
from that one handle; the rendition reads at most 8 MiB and converts in time linear in its length
(ADR-0020). Converting a subtitle is rewriting cue text with a pure function, not
transcoding media: see ADR-0020 for where that line is drawn.
