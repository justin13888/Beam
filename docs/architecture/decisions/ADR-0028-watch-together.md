# ADR-0028: Watch together over server-sent events

## Status

Accepted. Follows NFR-404 and [ADR-0010](ADR-0010-openapi-3-2-kynos.md); extends
[ADR-0004](ADR-0004-never-transcode.md). Settles [#711](https://github.com/justin13888/beam/issues/711).

## Context

People in different places want to watch the same title at the same moment. Beam direct-plays, so each
viewer already streams a file of their own, perhaps a different version. All they lack is a shared
position: a few small messages when somebody pauses or seeks.

The clients play. The server cannot tell what a player is showing, and a player's clock, its link and
its buffer are its own. So something has to say where the film should be, and each player has to get
itself there.

## Decision

### Transport: SSE down, requests up

The server sends each participant the room over **server-sent events**, and a participant acts on it
with ordinary **HTTP requests**. NFR-404 prefers this to WebSockets, and nothing here needs more:

- What people do is rare, a few requests a minute, so the cost of a request each does not matter.
- Requests keep the session cookie, the same-origin check, typed problems and the OpenAPI document. A
  WebSocket has none of them: its handshake is not covered by the same-origin check, and OpenAPI
  cannot describe its messages.
- `EventSource` reconnects by itself.

Every event is the **whole room**, not a change to it. A participant that missed some has lost nothing
once the next arrives, so there is no replay and no event id. A `revision` that only rises tells an
older room from a newer one, whichever way each came.

### The server holds the position

A room holds whether the film plays, a position, and when it was there on the room's own clock
(`clock_ms`, monotonic, from the room's start). Any reader can work out where the film is now, so
nothing is sent while it simply plays.

A client learns the offset between its clock and the room's from any response, taking half the round
trip as the way back, and keeps the reading with the shortest round trip. An event queued behind a
film on a slow link is therefore late, but not wrong.

A control request states **what should be true** (`is_playing`, `position_secs`) and not what was
pressed. It can be sent again safely, and one that is overtaken can be dropped. Where two people act at
once, the last to arrive decides.

### Each player follows

- Within a quarter of a second of the room: leave it alone.
- Up to a second away: play 5% faster or slower until it is back.
- Further than that: seek. Where the others will not wait for it, it aims ahead by as long as its last
  such seek took.

**One second is the agreed distance** between two viewers in step. Position is measured from the start
of the title, across the parts of a version that has several, so viewers may play different versions.

A pause or a seek the player did not make itself is the viewer's, however it was made: a button, a
key, a headset. Where the viewer may not control the room, a seek is undone, and a pause holds only
their own player until they press play and catch up.

### Who controls, and what a stall does

Everyone may play, pause and seek unless the host limits it to themselves. The host may choose, when
somebody's film stops to load, whether the others **wait** (the default) or **carry on**. A film still
loading for somebody who has just joined holds nobody up, and no stall holds the others for longer
than 30 seconds.

The host is whoever started the room. When they have left, the participant who has been there longest
becomes the host.

### Rooms are in memory

Beam runs as one process ([ADR-0018](ADR-0018-kubernetes-helm-chart.md)), and a room is worthless
once its viewers are gone, so rooms are kept in memory and nowhere else. A restart ends them, and
players go on alone. A title that is now hidden from the viewer is answered alike, so the client then
asks for the title itself, and closes the player where that is gone too. Someone whose stream drops keeps their place for 30 seconds, and a room nobody is
in ends. A user may have four rooms open, and a room holds 20 participants.

### An invitation grants nothing

The invitation is the address of the room, sent however people already talk to each other. It holds a
random id and no title. Beam offers no list of users to invite from: today only an administrator may
see who has an account, and this is no reason to change that.

Every request names the room, and is checked against **the caller's own access policy** (FR-610). A room
whose title the caller may not see answers exactly as one that does not exist, `404`
`watch-room-not-found`. So does a room the caller is not in, except to join it. An open stream asks
again every five seconds, as a file being sent does (issue #692), and ends when the session, the user
or the access has.

Participants see each other's display names. They are told so before they join. Administrators get no
list of rooms, since a room says who is watching what, which Beam never shows them. No log names the
title either.

## Consequences

- A viewer whose link cannot carry any version holds the others back for 30 seconds at a time. The
  host can then choose to carry on.
- A room plays one title. A show's next episode needs a new room.
- In a room the film plays at normal speed, and a viewer's own speed and automatic skips are off,
  because either would take everyone with it.
- Each participant holds one connection. Over HTTP/1.1 a browser allows six for each server, for all
  tabs together, which HTTP/2 lifts.
- The operations are in the `/v1` document, so the Android and Apple clients can follow. They do not
  yet: `beam-client-core` has no way to pass a stream on to them.

## Alternatives considered

- **WebSockets.** One connection for both directions, and a few milliseconds less for each message.
  The drift that players correct anyway is far larger.
- **Polling**, as the library change feed does. Someone else's pause would take as long as the
  interval to arrive.
- **The host's player as the clock.** Every other viewer would then stutter when the host's link does,
  and the film would stop when the host leaves.
- **WebRTC between the browsers.** It shows each participant the others' addresses, and still needs a
  server to introduce them.
- **A list of people to pick from.** It would show every user's name to every other.
