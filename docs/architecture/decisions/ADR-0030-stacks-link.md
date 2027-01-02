# ADR-0030: A link with one Stacks server, signed by the servers themselves

## Status

Accepted. Settles [#724](https://github.com/justin13888/beam/issues/724). Takes the product decision
[ADR-0017](ADR-0017-device-authorization-grant.md) left open, a second way to authenticate, for
servers only. Compatible with [ADR-0021](ADR-0021-v1-frozen.md): it adds operations and changes none.

## Context

[Stacks](https://github.com/justin13888/Stacks) is Beam's sister project and tracks what people watch.
The two are to share watch history and resume positions, and each to show what the other knows. That
takes two servers that call each other, often run by different people, perhaps across the internet.

Beam had one credential, a user's session. A server is no user: it has no browser to sign in with, and
it acts for many people.

The protocol is specified once for both repositories, in the Stacks repository: its
[peer protocol](https://github.com/justin13888/Stacks/blob/079aba145d3f95d0d1b1beac7d47ca55c2b2bba1/docs/peer-protocol.md)
and [ADR 0015](https://github.com/justin13888/Stacks/blob/079aba145d3f95d0d1b1beac7d47ca55c2b2bba1/docs/adr/0015-stacks-beam-link-protocol.md),
which says why it is what it is. This record is about Beam's side.

## Decision

### The protocol is the `stacks-link` crate

Keys, signatures, verification and the bodies of the operations come from `stacks-link`, a git
dependency pinned to a commit and the one source `deny.toml` allows beside crates.io. Beam has no second
implementation of any of it: two readings of a signature format are how one of them comes to accept
what it should refuse.

### One server, named by address and fingerprint

The operator configures this server's secret link key, the address people open Stacks at, and the
fingerprint of the Stacks server's key, and does the same at the other end. Nobody else is trusted and
nothing is discovered. The public key is fetched from the address and accepted only when it has that
fingerprint, so neither DNS nor a proxy can substitute another.

It is **all or none**. Part of a link looks connected and does nothing, so an incomplete or invalid set
stops the server at startup, naming the variable. Without any of it Beam is as it was.

The addresses must be `https://` unless a setting of its own says otherwise. Signatures stop forged
requests over plain HTTP too, but do not hide what is said, and answers are not signed.

`beam-server generate-link-key` makes a key and its fingerprint. It reads no configuration, as the key is
part of what is yet to be configured. The secret is shown once, and no page or log shows it again.

### Signatures are a scheme of their own

`PeerSignature` is a Kynos security scheme beside the session cookies, demanded by the operations under
`/v1/peer` and by nothing else. A session is not read there, and a signature is read nowhere else.

A signature covers the body, which a Kynos guard does not see. So the guard checks the receiver, the
time and both signatures over the head, which refuses a stranger before its body is read. The body
extractor then reads at most 256 KiB, compares the digest and spends the nonce. Only then does the
request count as the Stacks server's. An operation cannot take the body without that second step.

A refusal carries the protocol's problem type and not one of Beam's, because the Stacks server acts on
it. It is the one type outside Beam's own error reference, and `taxonomy_tests` allows it on these
paths alone.

### Nonces are in PostgreSQL

A request is valid for about two minutes. Beam remembers the nonce of each accepted one for as long, in
`link_nonces`. In memory, a restart would let every request of the last minutes be sent again. The
primary key is what refuses the second of two, so no check can race the insert.

When the nonce cannot be recorded, the request is refused with a `503` and not accepted unrecorded.

### A Stacks server that is down changes nothing

Beam checks it every minute, beside serving and never before it. The check reads the public key and the
`Date` of the answer, and so tells an administrator whether it is there, whether it is the right one, and
how far apart the clocks are. The clocks matter because a difference over 30 seconds has every signed
request refused.

A request whose signer's key is not known yet has Beam fetch it, at most once in ten seconds, as
anybody can claim to be the Stacks server. What was last seen is kept in memory and starts over with the
server; the first check fills it within seconds.

### Limits

Each of the two kinds of peer operation has 300 requests a minute for each address, apart from every other
budget. The Stacks server batches what it sends, so this is no setting.

## Consequences

- `GET /v1/peer/key` and `POST /v1/peer/links/end` exist. Users link their accounts since
  [#725](https://github.com/justin13888/beam/issues/725), which added the pairing operations, and watched
  titles are kept the same over a link since [#726](https://github.com/justin13888/beam/issues/726), which
  added `POST /v1/peer/events`. Resume positions are since
  [#727](https://github.com/justin13888/beam/issues/727).
- The crate brings `aws-lc-rs`, which Beam already links for TLS.
- The protocol changes in the Stacks repository. Beam follows by moving the pin.
- Replacing either key means configuring both servers again. The links between accounts are not affected.
- One Stacks server can be connected. Nothing in Beam generalises this to another service.

## Alternatives considered

- **A bearer token.** Whoever receives or logs one can use it, and it says nothing about the body it came
  with. It would also have to be kept as a secret by the other server.
- **Mutual TLS.** Most deployments end TLS at a reverse proxy, which would have to pass the certificate on.
- **Trusting the first key seen.** The moment of connecting is when an attacker on the way would act.
- **Nonces in memory**, as the logout tokens of an identity provider are. A replayed logout token only ends
  a session that had ended; a replayed watch event changes somebody's data.
