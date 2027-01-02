# ADR-0029: No built-in direct path to a server behind NAT

## Status

Accepted. Settles [#703](https://github.com/justin13888/beam/issues/703).

## Context

A server at home usually sits behind a router that refuses connections from outside. Reaching it takes a
forwarded port, a VPN or a tunnel. Beam's own apps could avoid that step: the app and the server would each
learn their outside address from a service on the internet, and then open an encrypted connection straight
to each other. #703 cites [Silo](https://github.com/Silo-Server/silo-server) as a server that ships such a path.

The question is who that would be for:

- **A server meant for the public** is on a network that accepts connections. It has an address and is
  reached over HTTPS there, so it has nothing to get around.
- **A server at home for a few people** can be reached over an overlay VPN, a private network between its
  owner's devices. Many of these already find a direct path through NAT, for every application and not
  only for Beam.

## Decision

**Beam will not build a direct path through NAT.** Beam is reached over HTTPS through the operator's
proxy, which terminates TLS. How that proxy is reached from outside belongs to whoever runs the server: a public
address, an overlay VPN or a tunnel.
[Reaching Beam from outside your home](../../../beam-docs/src/content/docs/operate/remote-access.mdx)
describes all three.

The answers to the questions #703 asked:

- **Would documenting a VPN serve the same people for far less work?** Yes, and this decides it. The page
  above exists, with a tested WireGuard recipe.
- **Is it faster than HTTPS over the same distance?** Not measured. Speed would not change the
  decision, because the people it is for are already served, so no prototype was built to measure. The one
  figure #703 cites, a Silo user whose direct path fell far below HTTPS when packets were lost, is a single
  report that nobody here has reproduced.
- **What does it add to the attack surface?** A second way in beside HTTPS, open to the internet, with its own
  handshake and its own proof of who each side is. The proxy in front of Beam, its certificate and any client
  certificates would not protect it.
- **What must the project run?** An address-discovery service, for as long as any app depends on it. It would
  learn the addresses of servers and viewers, and when they connect. Beam runs no such service today.
- **Which libraries does it need?** None was chosen. Any choice would be a networking stack to keep working in
  the server and in every native app.

## Consequences

- Somebody who has no public address that accepts connections, and cannot ask each viewer to run a VPN, needs a
  tunnel.
- Plain WireGuard, as in the recipe, still needs one forwarded port. Behind carrier-grade NAT, forwarding one
  does not help. What is left is a public address, asked of the provider or over IPv6 where both the home and the
  devices have it, an overlay VPN that finds the path itself, or a tunnel. Beam has a tested
  recipe for the tunnel, but has tried neither IPv6 nor such an overlay VPN.
- Devices that cannot run a VPN, such as a Chromecast, need a public address or a tunnel. A direct path in Beam's
  own apps would not have helped them, nor a browser.
- HTTPS stays the only way in from outside, so there is one thing to secure, measure and describe.
- Reversing this takes a new ADR. It should name people whom a public address, an overlay VPN and a tunnel all fail,
  and bring the measurements this one does without.

## Alternatives considered

- **A direct path in Beam's own apps**, as #703 describes. Rejected above.
- **Building an overlay VPN into Beam.** It would make Beam responsible for a VPN's keys and security updates, to
  save installing one.
- **Relaying video through a service run by the project.** #703 rules it out. The project would pay for everybody's
  video and see who watches from where.
