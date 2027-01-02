# Security Architecture

`beam-server` authenticates users via OIDC in the backend-for-frontend (BFF) pattern: the *server*
holds the OIDC client credentials and performs the Authorization Code + PKCE exchange; the browser
never sees an ID, access, or refresh token. The browser holds exactly one credential — the
session's httpOnly, `SameSite=Lax` cookie, `__Host-beam_session` where cookies are `Secure` and
`beam_session` on a plain-HTTP deployment ([ADR-0023](decisions/ADR-0023-host-prefixed-cookies.md))
— for everything, including video playback. A native
client with no browser signs in by the device authorization grant, which the server also runs
against the IdP itself, and holds the same opaque credential (see
[below](#device-authorization-grant) and [ADR-0017](decisions/ADR-0017-device-authorization-grant.md)).
A phone app signs in through the system browser and collects the same credential with a
[single-use code](#system-browser-sign-in-for-an-app). See
[ADR-0003](decisions/ADR-0003-oidc-bff-auth.md) for why OIDC/BFF and
[ADR-0005](decisions/ADR-0005-sessions-in-postgres.md) for why sessions live in Postgres.

## OIDC / BFF flow

1. **Login.** `GET /v1/auth/login` generates a PKCE verifier/challenge, `state`, and nonce, stores
   them in the single-use `pending_auths` table (see `data-model.md`), sets `state` as the
   `__Host-beam_oidc_state` cookie (`beam_oidc_state` on a plain-HTTP deployment; `Path=/`), and
   redirects the browser to the configured issuer's authorization endpoint. The callback reads the
   state only under the name the deployment set, so a state planted by a sibling host under the
   other name is not a login ([ADR-0023](decisions/ADR-0023-host-prefixed-cookies.md)).
2. **IdP authentication.** The user authenticates at the IdP (dev: the opt-in Dex behind the
   `dev-idp` compose profile, started by `mise run dev:up`; prod: any OIDC-compliant IdP —
   Keycloak, Authentik, Authelia, a hosted provider). The IdP redirects back with an authorization
   code.
3. **Callback.** `GET /v1/auth/callback` consumes the `pending_auths` row atomically (a `state`
   value is exchangeable at most once), exchanges code + PKCE verifier for tokens server-to-server
   (via the `openidconnect` crate), and validates the ID token's issuer, audience, signature, nonce,
   and expiry.
   Every server-to-IdP request (discovery, JWKS, token exchange) goes through `OidcHttpClient`
   (`beam-auth/src/utils/oidc/discovered.rs`): redirects are never followed, TLS is verified against the
   system trust store (plus the chart's `extraCA`), and requests are bounded (10 s to connect, 30 s in total) so an IdP that
   stops answering cannot stall startup discovery or a login.
   Discovery and the JWKS are not read once and trusted for the life of the process:
   `RefreshingOidcClient` (`beam-auth/src/utils/oidc/refreshing.rs`) retries a failed discovery in
   the background with backoff (5 s to 60 s), repeats a successful one hourly, and repeats it once
   more -- at most once a minute -- when an ID token's signature matches no known key, then verifies
   that same token again. A refresh that fails keeps the keys already held. A retired key is
   therefore trusted for at most about an hour after the IdP stops publishing it, while the IdP is
   reachable.
4. **JIT provisioning.** A `users` row is looked up (or created) by `(oidc_issuer, oidc_subject)` —
   there is no separate registration step. `is_admin` is recomputed here from the verified ID token's admin claim (below).
5. **Session creation.** An opaque, high-entropy token is generated; only its SHA-256 hash is stored
   in `sessions`; the cookie is set `HttpOnly`, `SameSite=Lax`, `Secure` per the resolution rules
   below. The IdP tokens are discarded — `beam-server` never talks to the IdP again mid-session.
   A session the browser already presented is deleted first, so the sign-in replaces it rather
   than leaving it alive beside the new one (issue #526).
6. **Subsequent requests.** Middleware hashes the presented cookie value, looks it up by
   `token_hash`, checks expiry, slides the idle expiry forward, and attaches the resolved user to
   the request. No session token ever appears in a URL, query string, or `<video>` `src`.
7. **Logout.** `POST /v1/logout` deletes the session row server-side (so a stolen cookie value is
   useless after logout) and clears the cookie; `POST /v1/logout-all` and
   `DELETE /v1/sessions/{id}` revoke other sessions. A sign-out at the IdP ends them too, where the
   IdP announces it ([below](#provider-logout)).

### With a client key

An operator whose IdP supports the FAPI 2.0 Security Profile sets `BEAM_OIDC_CLIENT_KEY` in place of
the client secret ([ADR-0026](decisions/ADR-0026-fapi-2-client-key.md)). `StrictClient`
(`beam-auth/src/utils/oidc/fapi.rs`) then makes every authenticated request to the IdP, and the flow
above differs so:

- **Client authentication** is a `private_key_jwt` assertion signed with Ed25519: the issuer as its
  only `aud`, a fresh `jti`, one minute to live. Nothing replayable is sent.
- **Login** pushes the authorization request to the IdP first (RFC 9126), and the browser is sent
  there with `client_id` and `request_uri` only. It cannot read or change the scope, redirect URI,
  `state`, nonce or PKCE challenge.
- **The callback** must carry the configured issuer as `iss` (RFC 9207); otherwise the code is sent
  nowhere. With a client secret, a wrong `iss` is refused and a missing one is not, as many IdPs
  send none.
- **The code and the tokens** are bound to a DPoP key (RFC 9449), derived from the client key so that
  every replica has the same one. A token that comes back unbound is refused. A request refused with
  `use_dpop_nonce` is sent once more with the nonce the IdP gave.
- **Startup** fails where the IdP's discovery document does not list all of this. An IdP that cannot
  be reached is retried, as above.

## Media grants

A client Beam does not drive -- an AirPlay or Cast receiver, an external player such as VLC -- is
handed a URL and fetches it itself, with no cookie. For it, a signed-in session asks
`POST /v1/files/{file_id}/grant` and receives `stream_url`, `download_url` and `expires_at`
([ADR-0022](decisions/ADR-0022-signed-media-grants.md)):

- The URLs carry a `grant` query parameter: an HMAC-SHA256 signature over the file, the user,
  their session and an expiry four hours out, under a 32-byte key drawn at startup and never persisted.
  Nothing is stored; a restart voids every grant outstanding.
- `MediaGrant` is its own Kynos security scheme, and only the four delivery operations
  (`GET`/`HEAD` of `/stream` and `/download`) accept it, as an alternative to the cookie. Any other
  operation answers a grant with 401, so a leaked grant opens one file's bytes and nothing else.
- A grant presented for a different file is 404. Every request made with a grant is held to the
  issuing user's access policy, so a title hidden after the grant was issued is hidden from it too.
- An expired or altered grant is 401; the reason is logged at `debug`, and the grant itself never.
- A grant lives no longer than the session that asked for it: the session is read on every use, so
  signing it out, revoking it, or disabling its user makes the grant a 401 on its next request
  (issue #692). A failed read is a 503.
- A request carrying both the session cookie and a grant is the session's: the cookie is tried
  first.

What each player hands over (issue #705):

- **Only a grant, to one file.** Whatever a television or another app is given carries a grant URL
  and at most the title and position to show. The session cookie is never in it, and neither are
  artwork, subtitles or scrub previews, which need the session.
- **Web** casts with the browser's own picker (the Remote Playback API, or AirPlay in Safari). No
  Google script is loaded and the content security policy is unchanged.
- **Android** sends Google's default media receiver a grant URL. "Open in another player" sends one
  in a `VIEW` intent, to the app the viewer picks.
- **Apple** opens every streamed file AVPlayer plays with a grant, because AirPlay hands a receiver
  the item's cookies along with its address. Where no grant can be had, the file plays with the
  session and `allowsExternalPlayback` is off.
- **Renewal.** A player that casts replaces the grant ten minutes before it expires, and goes on from
  where the film is. A television whose app has gone stops when its grant runs out, and so may one
  whose Android phone sleeps deeply past that moment (untried, below).
- **What a grant given to another app is worth.** Whoever holds the link can fetch that file for four
  hours, or until the session ends. The players say so where they offer it.
- **A certificate only the viewer accepted** is not known to a receiver, nor is a client certificate
  held by one. A server that needs either cannot be cast from.

## Device authorization grant

For a client with no browser (a TV), the server runs RFC 8628 against the IdP on the client's
behalf:

1. **Start.** `POST /v1/auth/device` calls the IdP's device authorization endpoint (read from
   discovery; absent → `501 device-login-unsupported`), stores the IdP's device code in
   `device_auths` keyed by the SHA-256 of a fresh 256-bit **device handle**, and returns the handle,
   the user code and the verification URI. The device code never leaves the server, so the client
   can only ever turn an approval into a Beam session — never into IdP tokens.
2. **Approve.** The user opens the verification URI on another device and signs in at the IdP.
3. **Poll.** `POST /v1/auth/device/token` claims the flow with a conditional `UPDATE` on
   `next_poll_at`: a poll inside the interval is answered `slow_down` by Beam without contacting the
   IdP, and the interval grows. A claimed poll makes exactly one token-endpoint request through
   `OidcHttpClient`. Both device requests authenticate as the code exchange does, with the one
   method `BEAM_OIDC_CLIENT_AUTH_METHOD` names -- `client_secret_basic` (the default, with
   `client_id` repeated in the form) or `client_secret_post` -- and a refusal is never retried with
   the other. For a client secret, discovery's `token_endpoint_auth_methods_supported` is not
   consulted: it lists what the IdP can accept, not the method Beam's client is registered with
   (ADR-0017 D151-9). With a client key both requests carry an assertion instead, and the poll a
   DPoP proof; Beam then does read that list, and does not start with an IdP that answers without
   `private_key_jwt` in it. The start and every `200`/`202`
   poll answer carry `Cache-Control: no-store` and `Pragma: no-cache` (RFC 6749 section 5.1). On
   approval the ID token is verified (signature, issuer, audience, expiry — there is no nonce in
   this grant), the flow row is deleted
   with `DELETE ... RETURNING` (so one approval mints one session), and steps 4–5 of the browser
   flow run unchanged through the shared `complete_login`. The session value is returned in the
   body; the client presents it as the `__Host-beam_session` cookie, which every deployment
   accepts.

**Phishing (RFC 8628 section 5.4).** Whoever starts a flow receives the session its user code
approves, so an attacker can start a flow and try to talk a victim into entering the code. Beam caps
a flow's lifetime at 30 minutes, makes every flow single-use, and relies on the IdP's approval
screen naming the client; the operator documentation tells users never to enter a code they did not
start. The residual risk is inherent to the grant.

**Handles are hashed at rest** like session tokens: a dump of `device_auths` cannot be replayed as a
poll.

## System-browser sign-in for an app

An app on a phone runs the browser flow above in the system browser, where passkeys work, and is
handed a code ([ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)):

1. **Start.** The app keeps a random verifier and sends its `S256` challenge to `POST /v1/auth/app`,
   which answers with the login path to open. Nothing is stored.
2. **Sign in.** Steps 1-4 of the browser flow run unchanged, with the challenge kept in
   `pending_auths`. The callback then mints no session: it serves a page asking "Sign in to the Beam
   app?", with a ticket that lasts ten minutes. The browser's own Beam session is left as it was.
3. **Confirm.** `POST /v1/auth/app/confirm` uses the ticket up and redirects to
   `net.justinchung.beam://sign-in?code=...`. That address is a constant in the server; no request
   can name another.
4. **Exchange.** `POST /v1/auth/app/token` deletes the code (`DELETE ... RETURNING`) before it looks
   at anything else, then checks its age, the verifier and that the account is still enabled, and
   mints an ordinary session.

**What each part stops.** Any app may register the same scheme. One that receives another's code
lacks the verifier, and presenting the code without it uses the code up and is recorded in the admin
log. One that starts a sign-in of its own is stopped by the confirmation, which nothing but the
user's tap answers: the page may not be framed, and the same-origin check applies to its form. A
user who confirms a sign-in they did not start is the residual risk.

Tickets and codes are stored only as SHA-256 in `app_logins`, and one is never accepted as the
other. Unknown, used, expired and mismatched codes all get the same `400 app-login-invalid`.

## Session model

- **Hashed at rest:** only `SHA-256(token)` is stored; a database dump does not expose usable
  sessions.
- **Two-tier expiry:** `idle_expires_at` slides forward on activity (`BEAM_SESSION_IDLE_DAYS`,
  default 14) up to the hard `absolute_expires_at` ceiling (`BEAM_SESSION_MAX_DAYS`, default 60),
  which never extends.
- **Server-side revocation:** revoking a session is a row delete — no JWT expiry windows or
  denylists. The cookie carries only an opaque token, never a signed claim bundle, sidestepping the
  JWT pitfall class (algorithm confusion, secret rotation, forgery on key leak) entirely.
- **Named, not fingerprinted:** a session keeps a short name such as "Firefox on Linux", made from
  the `User-Agent` at sign-in and changeable by its user. The `User-Agent` itself is not stored.

### When access ends

A session that is signed out, revoked or expired, a disabled user, and a title a policy no longer
allows are refused on the next request. A response already being sent is cut off too (issue #692,
`beam-server/src/services/stream_access.rs`): while it sends, a stream or download asks again every
**five seconds** whether its session, its user and its access still stand, and ends if one does not.
So the longest delay is five seconds.

- **An outage of the database** is not an end of access. A response goes on for at most **60 seconds**
  without an answer, then ends.
- **The cost** is at most one check per response every five seconds, none for a response shorter than that, and
  it does not extend the session.
- **An administrator's stop** (`DELETE /v1/admin/streams/{id}`) ends the response at its next read, and
  refuses that session that file for ten minutes with `409 stream-stopped`, or the player would just
  ask again. It ends nothing else; revoking the session or disabling the user does.
- **What was already sent stays sent.** A player goes on with what it buffered, and a finished
  download is the user's.
- **A watch-together room's event stream** is asked the same every five seconds. It ends at the first
  check that fails, an outage included: the player goes on alone and asks for its place again.

The list of running streams is in memory only: no history is kept. It shows user, device, address,
version and start time. It never shows or logs which title, and no setting changes that.

### Provider logout

`POST /v1/auth/backchannel-logout` takes the logout token of OpenID Connect Back-Channel Logout 1.0.
The token's signature, issuer, audience, age, event and `jti` are checked, a `nonce` is refused, and
a token is accepted once. A token with a `sid` ends the sessions of that sign-in at the IdP; one with only a `sub`
ends all of that user's. No session or origin check applies, because the IdP has neither.

- **It says nothing about users.** A valid token answers `204` whether or not it ended a session, and
  every refusal is the same `400 logout-token-refused`.
- **It is rate-limited** at 300 a minute per address, apart from the sign-in budget: an IdP that ends
  many sessions sends them all from one address.
- **Used tokens are remembered in memory.** After a restart one could be replayed for the few minutes until it is too
  old. It could only end sessions that began at the same sign-in, or that user's.
- **Sessions from before the upgrade** have no `sid`, nor do those of an IdP that sends none. Only a
  token with a `sub` alone ends them.
- **An IdP without it** ends nothing at Beam. Shorter `BEAM_SESSION_IDLE_DAYS` and
  `BEAM_SESSION_MAX_DAYS` bound how long a session outlives the account. Beam keeps no IdP token to ask with
  ([ADR-0003](decisions/ADR-0003-oidc-bff-auth.md)).

### The Stacks server

One other server may be connected ([ADR-0030](decisions/ADR-0030-stacks-link.md)). It presents no session:
it signs each request with its link key (`PeerSignature`), and only under `/v1/peer` is that read. Nor is
a session read there. `beam-server/src/routes/peers.rs` is the seam.

- **Who it is** is configured: an address and a key fingerprint. Its public key is fetched from the
  address and refused unless it has that fingerprint. No other server is trusted.
- **A request** is accepted when it names this server as its receiver, was made within the last moments
  (the clocks may differ by 30 seconds), has a valid Ed25519 *and* ML-DSA-65 signature, and its body has
  the signed digest. A stranger's is refused before its body is read, and a body over 256 KiB is not read.
- **Once only.** Its nonce is kept in `link_nonces` until the request is too old to be accepted, so a
  restart does not let one be replayed. Where the nonce cannot be recorded the answer is `503`.
- **It is rate-limited** at 300 a minute per address. A stranger claiming to be it can have Beam fetch the
  key at most once in ten seconds, from the configured address only, redirects not followed.
- **The secret** is in `BEAM_STACKS_LINK_KEY` and nowhere else. No log, error or page shows it; the admin
  area shows the fingerprints. `GET /v1/peer/key` gives anybody the public half.
- **The way between them** needs TLS, as the signatures hide nothing and answers carry none. Plain HTTP
  takes a setting of its own. We recommend a private network or a tunnel besides.

A user links their own account with theirs on Stacks, in their browser
([#725](https://github.com/justin13888/beam/issues/725), `beam-server/src/services/stacks_link/accounts.rs`).
Two secrets pass through it, each 256 random bits in the fragment of an address, which no server or proxy
receives:

- **The code** goes to Stacks. Beam keeps its hash, with the user and the session that asked. It can be
  spent once, within ten minutes. Spending it links nothing.
- **The confirmation** comes back. Beam takes it from the session that asked and from no other, and asks
  Stacks whether it is right. So whoever is sent somebody else's address cannot be made to complete it. The
  web app takes it out of the address at once, keeps it out of the sign-in's, and the server keeps it in
  memory only.
- **Accounts are never matched** by email, name or identity provider.
- **A link that is not active** is acted on for nothing: one that ended is answered `link-ended`, which has
  Stacks end its side; one whose user is disabled `link-suspended`; one Stacks has yet to confirm
  `link-pending`.
- **Ending one** holds at once, whether or not Stacks can be reached. Beam tells it each minute until it
  hears. Signing out does not end a link.

Over a link, each server tells the other what its user watched and where they stopped
([#726](https://github.com/justin13888/beam/issues/726),
[#727](https://github.com/justin13888/beam/issues/727), `beam-server/src/services/stacks_link/sync.rs`):

- **What leaves Beam** is which titles a linked user played or unwatched, when and how often, where they
  stopped, the length of the film or episode they stopped in, and the external
  ids of titles that are added, asked about for each linked user. Never a file, a library or an address.
  Stacks can so learn which titles the server has, including ones the user may not see.
- **What arrives** changes the watched state of the link's own user only, and never what they may see. It is
  kept for a title they may not see, where nothing shows it. The answer is the same whether or not Beam has
  the title, so it tells nothing of the library.
- **An event counts once**, by its id, besides its request being accepted once. A time in the future counts
  as the time of arrival, so a wrong clock cannot make a change win for ever.

### Recent sign-in

Deleting a library, changing a user's access or disabling them, and ending another user's sessions
need a session signed in within the last **15 minutes**; an older one gets `403
recent-sign-in-required`. Other administrator operations, stopping a stream included, do not.

This limits what a stolen administrator cookie can do. It is no proof that the person is there: an
IdP that still knows the browser signs it in again without asking.

## Cookie `Secure` resolution

The cookie's `Secure` flag defaults to whatever `BEAM_SERVER_URL`'s scheme implies (`https://` →
secure). If other configuration implies an HTTPS deployment (`BEAM_WEB_URL` or
`BEAM_EXTRA_ALLOWED_ORIGINS` contain `https://`) while cookies resolve insecure and no explicit
override is set, **startup fails with an error** rather than silently issuing an insecure session
cookie on an HTTPS deployment. Setting `BEAM_COOKIE_SECURE=false` explicitly is the escape hatch
for topologies where the heuristic is wrong (e.g. TLS terminated in front of a plain-HTTP origin);
it downgrades the error to a logged warning.

## CSRF model

Two deliberate layers protect cookie-authenticated state changes:

- `SameSite=Lax` is the primary defense — the browser does not attach the cookie to cross-site
  POST/PUT/PATCH/DELETE requests at all.
- The `/v1` router additionally enforces same-origin on every unsafe method: a request presenting
  an `Origin` (or `Referer`, as fallback) that doesn't match `BEAM_WEB_URL`, `BEAM_SERVER_URL`, or
  `BEAM_EXTRA_ALLOWED_ORIGINS` is rejected with `403` before reaching a handler. Requests with
  neither header pass (NFR-104): browsers always send `Origin` on a non-GET request, so its
  absence marks a non-browser client — a native app signing in by the device grant sends neither —
  while SameSite already stops the browser-based attack.
- Credentialed cross-origin *reads* are allowed only from the same origins: `/v1`'s CORS policy
  answers `Access-Control-Allow-Origin` (with `Access-Control-Allow-Credentials: true`) only for
  `BEAM_WEB_URL`, `BEAM_SERVER_URL`, and `BEAM_EXTRA_ALLOWED_ORIGINS`, so any other page —
  including a same-site sibling whose requests do carry the `SameSite=Lax` cookie — cannot read
  `GET /v1/me`, `/v1/sessions`, or the library (issue #348). Both layers read one list,
  `bootstrap::AllowedOrigins`, so an origin is never trusted to read but not write, or the reverse.

## Transport trust on the native clients

A native client trusts a server certificate the public roots accept, then one the device's own store
accepts, then one its user pinned, and nothing else (ADR-0012). On Android the device's store includes
the authorities its owner installed (`network_security_config.xml`), which an app otherwise ignores:
whoever can install an authority on the phone can read its Beam traffic, as they can a browser's. The
same holds on an iPhone, an iPad and a Mac, whose trust evaluation always includes them.

A TLS client certificate chosen for a server (#562) is identified by its alias in Android's KeyChain.
Beam stores the alias and never the key, and asks KeyChain to sign. The certificate names its holder,
so it is shown only to the server it was chosen for:

- the core follows only redirects that stay on the server's own origin;
- the media, image and download clients put the key only in sockets opened to the server's host and
  port, so a redirect that leaves it meets a socket with no key to offer;
- the sign-in browser answers the server itself, and for anybody else asks the user, naming them, and
  forgets the answer when the next sign-in starts.

The server never sees any of this: a certificate is demanded, checked and terminated by the ingress in
front of it, and is a condition of reaching Beam rather than an identity within it.

The core's connections agree their keys with `X25519MLKEM768`, a post-quantum hybrid, where the server
or proxy has it, so that what is recorded on the way stays unreadable to a quantum computer later. A
server without it is met on a classical exchange such as `X25519`. This covers what goes through the
core and nothing else: the sign-in page, playback, artwork and the bytes of a download have
TLS stacks of their own (on Android the WebView and OkHttp), and whether those offer the hybrid depends
on the platform's version.

From these versions the Android app works with a server that accepts *only* the hybrid. They were
measured on emulators (`mise run android:hybrid`, `../testing.md`), each with the WebView its system
image ships, and not on phones, whose vendors and Play system updates may change either stack:

| Path | Lowest version that works | Newest version that does not |
| --- | --- | --- |
| Playback, and the bytes of a download | Android 17 at API 37.2 | Android 17 at API 37.1 |
| Sign-in on the in-app page | WebView 133, on Android 16 (API 36) | WebView 124, on Android 15 (API 35) |
| Sign-in with a device code | Android 8.0 (API 26), the oldest the app supports | none |

No image tried ships a WebView between 124 and 133, so the first that works may be an earlier one than
133. API 26, 30, 35, 36, 36.1, 37.0, 37.1 and 37.2 were tried. On a device older than
API 37.2 the app signs in and browses but plays nothing. Posters and other artwork should be missing
there too: they were not measured, but the app fetches them from the server with the OkHttp client it
plays through. So keep a classical exchange such as `X25519` enabled beside the hybrid. Also not
measured: the system browser, which sign-in uses in place of the in-app page for a server whose
certificate the device already trusts ([ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)), and
the iPhone, iPad and Mac app.

Offering the hybrid is what the core's `aws-lc-rs` provider is for, and it is larger than `ring`, which
it replaced. The core built for `aarch64-apple-ios` in release, linked and stripped, went from 9.01 MB
to 10.42 MB (+1.41 MB, 16%), or +0.62 MB compressed. `.github/workflows/apple-slices.yml` builds every
Apple slice on demand and prints its size.

## Admin gating

`is_admin` is derived **solely** from a claim the IdP asserts in the verified ID token — the IdP is
the single, auditable authority (issue #85). An env-var email allowlist was deliberately removed:
trusting the IdP alone keeps the admin attack surface minimal to audit, with no server-side
side-channel grant to reconcile. `BEAM_OIDC_ADMIN_CLAIM` names the claim (e.g. `groups`) and
`BEAM_OIDC_ADMIN_VALUE` the expected value (boolean `true` when unset; otherwise a string equality
or array-contains match — see `../operations/configuration.md`).

Admin is recomputed and written to the `users` row at **every** login, so it both grants and
revokes: removing the claim at the IdP demotes the user at their next login, and with
`BEAM_OIDC_ADMIN_CLAIM` unset nobody is admin at all. There is intentionally no manual admin toggle —
a later admin UI displays the flag read-only. All admin mutations (library management, re-enrichment,
log viewing, the admin event stream) route through one shared admin-gating check.

## Per-user library access and content ratings

An administrator can restrict what one user sees (issue #263) with
`PUT /v1/admin/users/{id}/access`: the libraries granted to them, or every library, and the
highest content rating, as an age band (`all_ages` up to `adult`) that the
certifications of the US and other countries' boards are grouped into by the youngest age each is
for. The country whose certification is stored is the operator's choice
(`BEAM_CONTENT_RATING_COUNTRY`), the US one standing in where it has none. A label whose meaning
differs too far between countries (`A`, `S`) falls in no band, and a US label another country means
something older by is stored with that country (Canada's adults-only `R` as `R (CA)`). A user nobody restricted sees everything.

- **The title is the unit.** A movie or show is visible when one of the libraries it is linked to
  (`library_movies` / `library_shows`) is granted and its certification is within the ceiling.
  Its seasons, episodes, files, sidecar subtitles and art follow it, so a visible title's copy in a
  library that is not granted is still served: it is the same title.
- **Hidden is not found.** Every route given the id of something hidden answers exactly as for an
  id naming nothing -- the same `404` and problem type -- so a restricted user cannot tell a hidden
  title from a missing one. Lists (browse, continue-watching, history, the library reads) leave
  hidden titles out rather than refusing.
- **Fail closed under a ceiling.** A title whose certification Beam does not recognise, or that has
  none yet, is hidden from a user with a ceiling: an unrated title is not known to be within it.
  A file no title holds is hidden under any ceiling, and a library's file listing is closed to a
  user with one, since a file's path names its title whatever that title's rating.
- **No admin exemption.** An administrator is held to their own policy on the media routes; the
  `/v1/admin` operations, which manage every library, are not filtered.
- **Not shared by caches.** Art, stream, download and subtitle responses are
  `Cache-Control: private`: whether they are served at all depends on who asks.

The policy is read on every request that touches a title, so a change takes effect on the user's
next request; an unrestricted policy short-circuits every check without further reads.

**File delivery is the one exception, and only for a few seconds** (issue #462). A player seeking
through a file sends many Range requests to `/stream` (and a resumed download many to `/download`),
so the decision those make -- this user may have this file, and it is at this path -- is held in a
bounded in-process cache keyed by `(user, file)` for five seconds after it is resolved
(`beam-server/src/services/stream_cache.rs`). What that does and does not relax:

- **The session is not cached.** Every request still resolves the session cookie against the store and
  slides its idle expiry, so a signed-out or revoked session is refused on its very next request,
  and session-touch semantics are unchanged.
- **A policy change is immediate.** Replacing a user's policy forgets their cached grants, and a
  grant resolved from the old policy by a request still in flight is discarded rather than stored.
- **Anything else is at most five seconds stale.** A title linked to another library or re-rated,
  a file re-indexed to a new path, or a library removed is seen once the grant expires.
- **Only grants are held.** A hidden or missing file is resolved afresh on every request.

The file's bytes are always opened afresh, beneath its library root, on every request.

## Read-only media filesystem as a security boundary

The media library is mounted read-only, as a hard architectural invariant: even a worst-case
path-traversal bug in file-serving code cannot modify or delete library content. The server's own
writable storage (`BEAM_DATA_DIR`) is a separate location; nothing about playback or indexing writes
into the library tree. The API reinforces the boundary at another layer: clients only ever see
opaque IDs (`fileId`, `movieId`), never filesystem paths — every resource reference is resolved
server-side against the catalog. The AdminAuth-gated operational surface is a sanctioned exemption
(NFR-108): admin events, the admin event stream and the admin log carry the configured root path so
that the operator can fix it. Nothing there is a resource reference — no request path is ever
resolved from a client-supplied string.

File listings open to every signed-in user (`getLibraryFiles`, `GET /v1/libraries/{id}/files`)
carry each file's path relative to its library root, for display only — never the absolute path,
and never something a request resolves. The absolute path the delivery routes open stays in a
server-internal type (`LocatedFile`) that cannot be serialized into a response.

The indexer also *parses* files it did not write: the Kodi `.nfo` files beside the media. What an
NFO decides is FR-219's; this section is the hostile-input handling. Anyone who can drop a file
into a library can hand Beam one, so an NFO is treated as hostile input. It is opened read-only, only when it is a regular file (a symbolic link is never followed:
it is refused at the stat, which follows no link beneath the library root, and the open itself
follows none either, so a link swapped in between the two -- for the NFO or for a folder above it
-- fails to open; it also
carries `O_NONBLOCK`, so a FIFO swapped in opens at once and is refused as not a regular file
instead of blocking the scan),
and at most 1 MiB of it is read; bytes that are not UTF-8 are refused rather than guessed at; a
document type declaration is refused before parsing, so no entity is ever expanded (the billion
laughs); an NFO whose XML holds more than 10 000 `=` -- every attribute has one -- is refused
before parsing, because the parser checks an element's attributes for duplicates pair by pair and
one element of tens of thousands took seconds (`MAX_NFO_ATTRIBUTES`); and the XML parser
(`roxmltree`, which resolves no external resources) is capped at 10 000 nodes. `roxmltree` is
required at 0.21.2 or later: 0.21.1 parsed nested elements by recursion, so about a thousand levels
of nesting, well within the node cap, overflowed the scanner's stack. A rejected NFO is logged and ignored: the file is classified by its path. Subtitle
files are only stat-ed and their names read; their contents are never opened by the indexer.
The rules for symbolic links -- which reads and stats must resolve beneath the root with no link
followed, and what a path that meets one becomes -- are FR-212's (issue #238); what follows is how
they are enforced. A file that is only
stat'ed -- each entry the walk lists (a video's size, modification time and identity, a subtitle's
size and modification time, an NFO's change stamp), each walked video a scan compares with its row,
a subtitle on a watcher event -- is not opened: `beam_index::library_file::StatCursor` opens each
folder from the root with `O_NOFOLLOW | O_DIRECTORY` (on Linux `O_PATH`) and stats the file from
its folder with `fstatat(AT_SYMLINK_NOFOLLOW)`, refusing a link or anything but a regular file. It
keeps the folders it opened for the next file, so a walk costs one `fstatat` per file plus one
open per folder -- about what the `lstat` of a full path it replaces cost, and no open of the file,
which on an SMB or NFS library would be a round trip of its own. A video is opened only to be
hashed or probed (`beam_index::library_file::LibraryFile::open`), and everything recorded then
comes from that handle: its size, modification time and identity from the handle's `fstat`, its
content hash from the handle's bytes, and its streams from FFmpeg reading the same handle through a
custom I/O context (`StreamIo`), so FFmpeg never opens the path itself. Nothing is ever recorded
from a file that a link swapped in at the file or at any folder above it leads to. A stat or open
that meets such a link fails (`ELOOP`, `ENOTDIR`, or the opener's own refusal of a link or a
non-regular file), and the path is treated as missing, as a link the walk saw is. A stat or open
need not meet it, though: a folder the cursor of the current pass already holds, or a file already
opened, is read as it was when opened -- a folder removed since then fails with `ENOENT`, one
renamed away still reads its own files -- so for the rest of that pass a row beneath it may stay
present, with what it had recorded. The next pass opens the folder anew, refuses the link and marks
the row missing. Any
other failure to stat or open a file (a permission error, a transient I/O error, an `EINVAL` from a
filesystem) says nothing about it, and its row is left as it is (issue #179).

Delivery reads library files too, and a file can change between the scan that recorded it and the
request that reads it. Every file the server serves — a video on `/stream` and `/download`, a
subtitle file as stored or as WebVTT (FR-512) — is opened through the same helper as an NFO
(`beam_index::library_file::open_regular_file`), which takes the library root and the path
beneath it and follows no symbolic link anywhere below the root. On Linux the kernel resolves the
path from the open root with `openat2(RESOLVE_NO_SYMLINKS | RESOLVE_BENEATH)`; on other Unix, and
on a Linux kernel without `openat2`, it is walked from the root one `openat` at a time, each folder
with `O_NOFOLLOW | O_DIRECTORY` and the file with `O_NOFOLLOW | O_NONBLOCK`. Only plain names are
accepted beneath the root (no `..`, no absolute path), and the open is refused unless the handle
`fstat`s as a regular file. The root itself is opened as configured: it is the administrator's
choice of folder, and one that is itself a link is followed. So a file -- or any folder above it --
replaced by a symbolic link to something outside the library (`/proc/self/environ`, a secrets
file), or a file replaced by a FIFO or by a device such as `/dev/zero`, answers
`#source-file-missing`, as a deleted file does, and is never read. Length,
modification time and every byte served come from that one handle, never from a second lookup of
the path. A subtitle is treated as hostile input as an NFO is: the WebVTT rendition reads at most
8 MiB of it, checked against the handle's size and again against the bytes read, and converts it in
time linear in its length whatever markup it holds, so a crafted file cannot hold a worker for
longer than an honest file of the same size.

## Operational hardening

- Startup logs redact secrets: `ServerConfig` has a hand-written `Debug` impl that redacts
  credential fields, and destructures all fields so adding a config field without classifying it is
  a compile error.
- Rate limiting: in-process token buckets (see `beam-server/src/routes/rate_limit.rs`) guard the auth
  endpoints (`/v1/auth/login`, `/v1/auth/callback`, `/v1/auth/device`, `/v1/auth/app/confirm`,
  `/v1/auth/app/token`), device-login polls
  (`/v1/auth/device/token`, their own class), the link probe (`GET /v1/link-probe`, 30 a minute and not a setting), the peer operations (`/v1/peer`, 300 a minute and not a setting) and the search class (`GET /v1/media`, browse and search, and `GET /v1/people`, people search),
  keyed per client IP, returning `429` with a `Retry-After` header when exceeded. Streaming/download
  paths are excluded on purpose. Enforced since [#69](https://github.com/justin13888/beam/issues/69);
  tunable via `BEAM_RATE_LIMIT_*` (see [configuration](../operations/configuration.md)).

## Response headers

`Strict-Transport-Security` and a `Content-Security-Policy` are each the operator's to switch on
(issue #526), and both are off by default: the usual deployment sends them from its reverse proxy,
and a second copy of a policy is one more to keep in agreement.

- **HSTS.** `BEAM_HSTS_MAX_AGE_SECS` (and `BEAM_HSTS_INCLUDE_SUBDOMAINS`) make the server send the
  header on every response -- the API, `/metrics`, `/openapi`, and refusals and unknown paths
  alike. Only over HTTPS, as RFC 6797 section 7.2 requires: the server never terminates TLS, so
  "over HTTPS" is what a trusted proxy's `X-Forwarded-Proto` says, and where no trusted proxy says
  anything, the rule the session cookie's `Secure` already follows (above): `BEAM_COOKIE_SECURE`
  where it is set, otherwise `BEAM_SERVER_URL`'s scheme.
  A proxy nobody listed in `BEAM_TRUSTED_PROXIES` is not believed, so a client cannot switch the
  header on or off by writing the field itself. A policy is per host, so in the same-origin
  deployment it covers the web client too.
- **CSP.** `BEAM_CONTENT_SECURITY_POLICY` is sent, as written, on every response the server sends
  but one: the page that confirms an app's sign-in carries a policy of its own, always, because it
  has to name the app's address in `form-action` ([ADR-0024](decisions/ADR-0024-system-browser-sign-in.md)).
  For the API alone the strict choice is `default-src 'none'; frame-ancestors 'none'`.
- **The web client's CSP is not a toggle.** The `beam-web` image's Caddy configuration always sends
  `Content-Security-Policy` (scripts and styles from its own origin only, connections, images and
  media to its own origin and any other API origin it was built against, no framing). It also admits
  compiling WebAssembly, though not `eval`, and media the page's own script supplies as a `blob:`, both
  for Matroska playback ([ADR-0025](decisions/ADR-0025-browser-matroska-playback.md)). Subtitles in a
  file are drawn in a worker with limits on memory, fonts and time
  ([ADR-0027](decisions/ADR-0027-browser-audio-decoders-and-drawn-subtitles.md)). With the policy go
  `X-Content-Type-Options`, `X-Frame-Options: DENY` and `Referrer-Policy`. The published image is built against none: the
  bundle calls the origin the page came from, and the policy is `'self'` alone. An image built with
  `C_STREAM_SERVER_URL` takes both from that one argument, so the policy cannot disagree with what
  the bundle requests. It sends no HSTS: Caddy there serves plain HTTP behind the proxy.

Neither header is in the OpenAPI document: whether either is sent is deployment configuration, and
the document may not depend on that (ADR-0010) -- the reason the CORS headers are not described
either.

## Security review (issue #526)

A bounded review of the trust boundaries against ADR-0003, ADR-0016, ADR-0017 and ADR-0022 and the
model above, over seven named attacks. Each is closed by a change with a test that fails on the code
before it, or by a test pinning the reason it does not apply. What the review found beyond those
seven is filed rather than fixed here.

| Attack | Verdict | Evidence |
|---|---|---|
| Session fixation | **Not vulnerable; hardened.** The callback always mints a fresh opaque token, so a value planted in the cookie is never adopted. It used to leave the session the browser presented alive, though: a session someone planted, or the one a previous user of a shared browser left, outlived the sign-in that replaced it. The callback now ends it before minting (a store failure is a 500 that mints nothing). | `auth_tests`: `signing_in_mints_a_fresh_session_and_ends_the_one_the_browser_held`, `a_sign_in_whose_held_session_cannot_be_ended_is_500_and_mints_nothing` |
| CSRF by method or content type | **Not vulnerable.** Every unsafe method is origin-checked, not only `POST`; `Origin: null` (sandboxed frames, `data:` documents) is refused, not read as no origin; and every body is read as JSON, so the three content types a form or an unpreflighted `fetch` can send are a 415 before any handler runs. | `middleware_tests`: `every_unsafe_method_is_checked`, `a_null_origin_is_refused`, `a_write_with_a_form_or_text_body_is_refused_and_changes_nothing` |
| Open redirect in the login flow | **Not vulnerable.** The `redirect` is reduced to a path at login, and the callback's `Location` is always `BEAM_WEB_URL` followed by that path, so no value can change the host. The device flow redirects nowhere: its verification URI is the IdP's. | `auth_tests`: `a_hostile_redirect_lands_on_the_web_root_after_callback` |
| Path traversal and symlink escape | **Not vulnerable.** A library root is canonicalised and must stay beneath `BEAM_VIDEO_DIR` (`OsPathValidator`); delivery never takes a path from a client and opens files beneath the root following no link (above). | `library_tests`: `symlink_pointing_outside_root_is_rejected` and its neighbours; `stream_tests`: `a_video_replaced_by_a_link_is_not_followed`, `a_folder_above_a_video_replaced_by_a_link_is_not_followed` |
| IDOR on user-scoped resources | **Not vulnerable.** No user-scoped operation takes a user id: progress, history, lists, preferences and sessions are keyed by the caller's session, a session id names one only within the caller's own, and a subtitle id only within its file. `/v1/admin` operations all demand the admin scope. | `session_tests`: `one_user_cannot_revoke_another_users_session_by_its_id`; `playback_tests` and `lists_tests` (one viewer's state is not another's); `contract_tests` (every `/v1/admin` operation requires `admin`) |
| Timing-unsafe comparisons | **Not exploitable; hardened.** Session tokens and device handles are looked up by their SHA-256, and a grant's tag is checked with `verify_slice`, so none is compared in memory. The one that was, the login `state` against its cookie, used `!=`; it is now `opaque_token::matches`, a constant-time comparison. | `opaque_token`: `a_secret_matches_only_itself`; `auth_tests`' state-mismatch cases |
| Grant replay across users | **Not vulnerable beyond what ADR-0022 accepts.** A grant names one file and one user and is signed over both, so it cannot be moved to another file (404) or re-signed for another user (401); every use is held to the issuing user's current policy and their `disabled` flag; and a request that also carries a session is the session's. A leaked grant URL fetching its one file for up to four hours is the residual risk ADR-0022 records. | `stream_tests`: `a_tampered_grant_is_401`, `a_grant_for_one_file_is_not_found_for_another`, `a_grant_of_a_disabled_user_is_401_until_re_enabled`, `a_request_with_both_a_cookie_and_a_grant_is_the_sessions`; `access_tests`: `a_grant_is_held_to_its_users_access_on_every_request` |

### Not yet tried for issue #692

What issue #692 added is covered by automated tests only. To try during the release candidates:

- on a real phone, tablet and TV, and with AirPlay and Cast: what each player shows when its stream is
  cut off or stopped;
- on real devices: the session names, and signing in again when a change needs it;
- a sign-out at each provider that the
  [provider table](https://beam.justinchung.net/operate/identity-and-access/#signing-out-at-your-provider)
  lists as supporting it.

### Not yet tried for issue #705

Casting is covered by automated tests with stand-in receivers only. To try during the release
candidates:

- casting to a real Chromecast from Android, Chrome and Edge, and AirPlay to a real Apple TV from
  iOS, macOS and Safari: starting, seeking, a film in parts, a version the television cannot play,
  and disconnecting;
- a film that runs past the four hours of a grant, on each;
- the same from Android with the phone's screen off throughout: the timer that replaces the grant, and
  the one that reports progress, stand still while the phone sleeps deeply and nothing keeps it awake,
  so the film may stop at four hours;
- disabling the user while a television plays;
- opening a file in VLC and another player on Android, iOS, macOS and a desktop browser;
- skip buttons, chapters and scrub previews with a real TV remote, TalkBack, VoiceOver and a phone.

### Added for issue #713

| Threat | What stands against it | Evidence |
|---|---|---|
| An image, chart or download is not what this repository built | Each is signed with the release workflow's own GitHub identity, with no key to steal ([ADR-0009](decisions/ADR-0009-release-engineering.md)); [one command](../operations/deployment.md#verify-a-release) checks it | The release checks its own signatures before it moves `latest`; `scripts/rehearse-signing.sh` |
| An action or a base image is replaced under its tag | Every one is pinned by digest, and the FFmpeg source by checksum | `check:pins`, `check:ffmpeg-version`, `scripts/build-ffmpeg.sh` |
| A database left on the password of an example | There is no default, and the server refuses every published one | `beam-server/tests/startup.rs`, `published_password` |
| A fault in a parser takes over the host | A read-only root, no capabilities, no new privileges, and memory and process limits; no container of the default stack has the engine's socket | `check:compose-invariants` |

**What remains: FFmpeg parses untrusted files inside the server process.** A media file that exploits
a flaw in it runs code as the server, which holds the database credentials, the identity provider's
secret and the metadata keys, and can read every library. There is no sandbox around it (issue #693,
decided against). What narrows it: the build has only the demuxers and decoders Beam uses, and no
network protocol, device or program ([ADR-0007](decisions/ADR-0007-vendored-ffmpeg-local-dev.md));
FFmpeg never opens a path itself; libraries are mounted read-only; and the container limits above.
Take media only from sources you trust, and upgrade when a release updates FFmpeg.

### Added for issue #692

| Threat | What stands against it | Evidence |
|---|---|---|
| A revoked session, disabled user or hidden title keeps streaming on an open response | Cut off within five seconds, 60 in a database outage (above) | `stream_cutoff_tests` |
| A forged, expired, replayed or misdirected logout token ends somebody's sessions | Every check above, before any session is looked up | `logout_tests`, `backchannel_logout_tests` |
| The logout endpoint tells whether somebody has an account | One answer for every valid token, one for every refused one | `backchannel_logout_tests` |
| A stolen administrator cookie deletes libraries or locks people out | A recent sign-in for the riskiest changes | `admin_sessions_tests` |
| An administrator watches what people watch | The stream list has no title, file or library | `admin_sessions_tests` |
| The problems list tells an attacker where to look | Administrators only; no secret, path or address in it | `problems_tests` |

### Added for issue #724

| Threat | What stands against it | Evidence |
|---|---|---|
| A stranger calls a peer operation, or answers at the Stacks server's address | Both signatures against a key held to the configured fingerprint | `peers_tests`, `stacks_link_tests` |
| A request is altered, sent to another server or sent again, also after a restart | The signed digest, receiver and time, and the nonce in PostgreSQL | `peers_tests`, the `LinkNonceRepository` contract |
| A stolen session calls a peer operation, or a signature reads a user's data | Two schemes, neither read where the other is expected | `peers_tests` |
| A flood of signatures or large bodies exhausts the server | Its own rate limit, the head checked before the body, 256 KiB at most | `peers_tests` |
| The link key leaks through a log or a page | Redacted in `Debug` and in errors; only fingerprints are shown | `settings_tests` |

### Added for issue #725

| Threat | What stands against it | Evidence |
|---|---|---|
| A user is sent an address that links an attacker's account to theirs | The confirmation counts only in the session that asked for the code | `a_confirmation_counts_only_in_the_session_that_began` |
| A code or confirmation is guessed, or used again | 256 random bits, one use, ten minutes, only the code's hash stored | `a_code_that_is_unknown_expired_or_used_is_refused`, the `StacksLinkRepository` contract |
| A confirmation leaks from the browser's address or history | It is in the fragment, and removed before anything is sent | `connect.stacks.test.tsx` |
| Stacks keeps reading after a user disconnected or was disabled | The link is looked up for every request, and ends here first | `a_disconnect_holds_at_once_and_stacks_hears_of_it_when_it_is_back`, `disabling_a_user_suspends_their_link` |

### Added for issue #726

| Threat | What stands against it | Evidence |
|---|---|---|
| An event reveals whether Beam has a title, or gives access to it | One answer for every event, and access is never read or written | `what_beam_cannot_use_is_acknowledged_and_dropped` |
| An event is sent twice, late, or with a time in the future | Its id is kept, the newest change wins, and no time is later than its arrival | `peer_sync_tests`, the `WatchSyncRepository` contract |
| Stacks being down loses a change or delays playback | Each is stored with the watched state, and sent from the background | `what_happens_while_stacks_is_down_arrives_later_in_order` |

### Added for issue #727

| Threat | What stands against it | Evidence |
|---|---|---|
| A late or wrong position moves where a title resumes | The newest change wins, and a position is kept within a file of the same length | `a_position_on_stacks_resumes_here_unless_something_newer_was_done`, `a_position_is_kept_within_a_file_of_the_same_cut` |
| Hours of playback while Stacks is down fill the database | One position waits per title and link | `watching_goes_on_while_stacks_is_down_and_only_the_last_position_is_sent` |

Filed as follow-up:

- [#539](https://github.com/justin13888/beam/issues/539), since fixed: neither cookie name carried
  the `__Host-` prefix, so a page on a sibling subdomain could toss a `beam_oidc_state` (login CSRF
  into the attacker's account) or a `beam_session` into a victim's browser. Where cookies are
  `Secure` both are now `__Host-` cookies and the unprefixed names are refused
  ([ADR-0023](decisions/ADR-0023-host-prefixed-cookies.md)); `auth_tests`:
  `a_callback_presenting_only_an_unprefixed_state_cookie_is_refused_where_cookies_are_secure`,
  `session_tests`: `only_a_plain_http_deployment_accepts_the_unprefixed_session_cookie`.

## Threat model notes

**Why a cookie works for the `<video>` tag.** Range-request fetches from a player are subresource
requests: the browser attaches the httpOnly cookie without ever exposing it to page JavaScript.
Beam's deployment model is same-site in dev (different ports on `localhost`) and same-origin in prod
(one reverse-proxy origin), so the cookie is reliably attached to media requests — no query-string
token workaround is needed, and none exists. A cross-site embed of Beam's `<video>` on a third-party
page does not receive the cookie under `SameSite=Lax`, which is accepted: Beam's media is not meant
to be hotlinked.

**An invitation to watch together grants nothing**
([ADR-0028](decisions/ADR-0028-watch-together.md)). It is a room's address: a random id and no title.
Whoever opens it is held to their own session and access policy (FR-610) on every request, and a room
that plays what they may not see answers exactly as one that never existed
(`routes::watch_together` tests). What does cross between users is the display name of everyone in the
room, which the page says before joining. Somebody in a room who is allowed to control it can disturb
the others by pausing and seeking; the host can keep that to themselves, but cannot remove anyone.
Administrators get no list of rooms, and no log names what one plays.

**No server-side transcoding narrows the attack surface.** The playback path is a plain byte-range
file server — no external process invocation with attacker-influenceable inputs. See
[ADR-0004](decisions/ADR-0004-never-transcode.md).

**Artwork does not leave the deployment.** Poster and backdrop URLs are Beam's own
`/v1/artwork` paths: the server fetches each image from the provider once and serves it from its
cache, so no viewer's client contacts TMDB or AniList and neither CDN can observe who is browsing
what ([ADR-0015](decisions/ADR-0015-artwork-served-by-beam.md), NFR-501). This replaces the
residual risk [ADR-0008](decisions/ADR-0008-image-cdn-direct.md) accepted.

**The artwork endpoint is not an open proxy.** The only URL it will fetch is one enrichment itself
wrote onto a row; a client sends a title id and two enum variants, never a URL, so there is no
allowlist to maintain and no bypass to find. The outbound fetch additionally refuses anything that
is not `https`, will not follow a redirect off `https`, refuses an over-large body before reading
it, accepts only image content types, and carries no Beam credential (NFR-502) — the client is
built with no cookie jar, so there is nowhere for the session cookie to be attached from.

**Why a cookie works for an `<img>` tag.** The same reason it works for `<video>` above: artwork is
a subresource request, and every supported deployment is same-site, so `SameSite=Lax` attaches the
session cookie without it ever reaching page JavaScript.
