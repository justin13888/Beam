# ADR-0026: A client key turns on FAPI 2.0

## Status

Accepted. Refines [ADR-0003](ADR-0003-oidc-bff-auth.md) and
[ADR-0017](ADR-0017-device-authorization-grant.md) (D151-9: how Beam authenticates to the IdP).
Settles [#630](https://github.com/justin13888/beam/issues/630).

## Context

Beam proved itself to the identity provider with a client secret, and sent the authorization request
through the browser's address bar. A provider that enforces the
[FAPI 2.0 Security Profile](https://openid.net/specs/fapi-security-profile-2_0-final.html) refuses
both. symbolon, for one, worked with Beam only through its `legacy_` settings, which give up what the
profile protects: a secret can be replayed by whoever sees it once, and a request in the browser can
be read and changed there.

Most providers do not enforce the profile, and many do not support it, so a secret has to keep
working.

## Decision

**The credential chooses the mode.** `BEAM_OIDC_CLIENT_KEY` holds an Ed25519 private key in place of
`BEAM_OIDC_CLIENT_SECRET`; setting both stops the server. With the key, all of this applies, and none
of it can be turned off:

- `private_key_jwt` with the issuer as the only `aud`, a fresh `jti`, and 60 seconds to live;
- pushed authorization requests (RFC 9126), so the browser carries only `client_id` and
  `request_uri`;
- DPoP (RFC 9449) on every token request, with the code bound to the same key by `dpop_jkt`, one
  retry on `use_dpop_nonce`, and a token that comes back unbound refused;
- `iss` (RFC 9207) required in the callback, checked before the code is sent anywhere.

The device grant's requests use the key as well. Beam makes no request with an access token, so there
is nothing else to send a proof with.

**Support is checked, not assumed.** The discovery document must list everything above. Where it does
not, the server refuses to start and names what is missing. An IdP that cannot be reached is still
retried in the background: only an answer that no retry would change is fatal. Once the server runs,
nothing found in a discovery document stops it. A provider first reached then, and found to lack
support, leaves sign-in off and the reason logged. One that supported it before keeps its last good
discovery, as after any failed refresh.

**`EdDSA` only.** The profile allows PS256, ES256 and EdDSA with Ed25519. One algorithm leaves nothing
to configure or to get wrong, and symbolon accepts no other.

**The DPoP key is derived** from the client key, by SHA-256 under a fixed label. It has to be the same
at the callback as when the request was pushed, and those can be handled by two replicas, or by one
server before and after a restart. A random key per process would fail those sign-ins, and one per
sign-in would have to be stored. Using the client key itself would have one key sign two kinds of
statement.

**The public key is logged at startup**, as a JSON Web Key with its RFC 7638 thumbprint as `kid`. The
operator registers it at the provider.

**A wrong `iss` is refused with a client secret too.** RFC 9207 asks that of every client that reads
it. A missing one is not, because many providers send none.

## Consequences

- With a key, a leaked log, proxy or browser history holds nothing that can be used to sign in.
- A provider that drops support, or that a proxy serves a different document for, keeps Beam from
  starting at its next restart. That is the price of never falling back to weaker requests silently.
- Clocks matter: an assertion lasts a minute.
- `beam-auth` builds these requests itself, since `openidconnect` 4.1 has no client assertions, PAR or
  DPoP. The crate still does discovery, builds the authorization request and verifies ID tokens.
- Changing the key without a gap needs the provider to accept two at once. Beam holds one.

## Alternatives considered

- **A setting for each part** (PAR on, DPoP on). Every combination would need testing, and the weaker
  ones are what this exists to avoid.
- **`private_key_jwt` as a third `BEAM_OIDC_CLIENT_AUTH_METHOD`.** It would leave PAR and DPoP to be
  guessed from discovery, where a changed document could turn them off unnoticed.
- **Turn sign-in off and keep running when support is missing.** Streaming would survive a restart,
  but a misconfiguration nothing will fix on its own would be a line in the log.
- **Mutual TLS** (RFC 8705), the profile's other option. It needs certificates, and a proxy in front of
  the provider that passes them on.
