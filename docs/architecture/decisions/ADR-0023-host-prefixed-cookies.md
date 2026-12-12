# ADR-0023: Session and login-state cookies carry the `__Host-` prefix

## Status

Accepted. Refines [ADR-0003](ADR-0003-oidc-bff-auth.md) and
[ADR-0017](ADR-0017-device-authorization-grant.md) (D151-3: the session cookie is the one credential
every client presents). A change to `/v1` in place under the security-fix exception of
[ADR-0021](ADR-0021-v1-frozen.md). Settles [#539](https://github.com/justin13888/beam/issues/539),
found by the security review of [#526](https://github.com/justin13888/beam/issues/526).

## Context

Beam's two cookies, `beam_session` and `beam_oidc_state`, were host-only -- the server sets no
`Domain` -- but a browser still accepts a cookie of the same name that *another* host of the same
site sets with `Domain=<parent>`, and sends both to Beam. So whoever controls `evil.example.com`
could, against `beam.example.com`:

- **Login CSRF through the state cookie.** Start a login of their own, plant
  `beam_oidc_state=<that state>` with `Path=/v1/auth` (so it is sent before Beam's own), and send
  the victim to the callback with the attacker's `state` and `code`. The victim is signed in to the
  attacker's account, and what they then watch or add lands in the attacker's history and lists.
- **Session tossing.** Plant `beam_session=<the attacker's own session>`. Until the victim signs in
  again they act as the attacker.

`SameSite=Lax` does not help: it is about which site a request comes from, not which host set the
cookie. A cookie whose name starts `__Host-` is accepted by a browser only if it is `Secure`, set
from a secure origin, with `Path=/` and no `Domain` -- so no other host can set one.

`__Host-` requires `Secure`, and Beam supports a deployment serving plain HTTP
(`BEAM_COOKIE_SECURE=false`, typically a LAN), where a browser would silently drop such a cookie.
And the OpenAPI document may not depend on configuration ([ADR-0010](ADR-0010-openapi-3-2-kynos.md)).

## Decision

**The cookie names follow `Secure`.** Where the deployment's cookies are `Secure` (an HTTPS
deployment) it sets `__Host-beam_session` and `__Host-beam_oidc_state`; where they are not it sets
`beam_session` and `beam_oidc_state`. Both cookies are `Path=/` in either configuration -- the state
cookie moves from `/v1/auth` -- so the two differ only in the prefix and `Secure`.

**An HTTPS deployment refuses the unprefixed names.** A bare `beam_session` is a 401, the callback
reads only `__Host-beam_oidc_state`, and signing out or signing in again never acts on a bare
`beam_session`. On such a deployment an unprefixed cookie is one Beam never set.

**`__Host-beam_session` is accepted everywhere.** A plain-HTTP deployment reads it as well as
`beam_session`, prefixed first. So a client that presents the session itself -- `beam-client-core`,
after a device login or after lifting the cookie from a sign-in web view -- presents
`__Host-beam_session` and works against any server.

**The document names both, as two schemes.** `BeamSession` is the `__Host-beam_session` cookie;
`BeamSessionPlainHttp` is the `beam_session` cookie, described as accepted only by a plain-HTTP
deployment. Every session operation requires either (a Kynos `AnyOf` requirement), and the admin
operations demand the `admin` scope of either. The document is identical whatever the
configuration, and every cookie the server reads is in it. `POST /v1/logout` and the callback read
the cookies as optional cookie parameters under all four names.

**No deprecation window.** Accepting `beam_session` on an HTTPS deployment for a release would be
exactly the tossing this closes, so `api-stability`'s security-fix exception applies rather than a
`/v2`. No release had shipped when this landed, so no installed client is stranded; a browser signed
in before the upgrade is signed out once, and the session it held stays listed under
`GET /v1/sessions` until it expires or is revoked.

## Consequences

- A sibling host can no longer sign a browser in to its own account, or plant its own session, on
  an HTTPS deployment. A plain-HTTP deployment gains nothing: it cannot, and it is already open to
  anyone on the network path.
- A client lifting the session out of a sign-in web view looks for either name, prefixed first,
  and hands the core the value alone; `beam-client-core` exports the list
  (`session_cookie_names`), and the Android and Apple sign-in screens read it.
- Clearing a `__Host-` cookie needs a removal that is itself `Secure` with `Path=/`, or the browser
  ignores it; the server sends one.
- Requests that add `Cookie: beam_session=...` by hand (`curl -b`) against an HTTPS deployment must
  use `__Host-beam_session`.

## Alternatives considered

- **Always `__Host-`.** Simplest, but a plain-HTTP deployment could never sign a browser in.
- **One documented scheme, with the plain name as an undocumented alias** (a layer renaming the
  cookie before authentication). The server would read a cookie its document never names -- the
  local exception CLAUDE.md rule 3 exists to prevent.
- **Keep accepting `beam_session` everywhere for a deprecation window.** Leaves the attack open for
  that window on every HTTPS deployment, for clients that do not yet exist.
