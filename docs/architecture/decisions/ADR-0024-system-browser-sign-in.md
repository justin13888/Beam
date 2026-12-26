# ADR-0024: Phones sign in through the system browser, with a single-use code

## Status

Accepted. Extends [ADR-0003](ADR-0003-oidc-bff-auth.md) and amends
[ADR-0012](ADR-0012-native-client-rust-core.md) and
[ADR-0017](ADR-0017-device-authorization-grant.md) (D151-8: a phone's default sign-in is no longer
the WebView). Settles [#613](https://github.com/justin13888/beam/issues/613) for Android and
[#627](https://github.com/justin13888/beam/issues/627) for Apple.

## Context

`beam-android` signed a phone in inside an in-app WebView and lifted the session cookie out of it.
A WebView cannot use the passkeys a phone holds for the identity provider's site unless that site
names the app, which a self-hosted provider's never does. A provider that accepts only passkeys, such as Pocket ID,
therefore could not be signed in to that way. The device grant (ADR-0017) is a way round only where
the provider offers it.

The system browser can use passkeys, and already holds the user's provider session. But an app
cannot read its cookies, so the server has to hand the session over some other way, through a link
that any app on the device may try to receive.

## Decision

**The browser runs the ordinary login, and hands the app a single-use code bound to a verifier only
that app holds.**

1. The app draws a random verifier, keeps it, and sends its `S256` challenge to
   `POST /v1/auth/app` (`startAppLogin`), which answers with the path to open. A server without the
   operation answers 404, and the app uses its WebView.
2. `GET /v1/auth/login?app_challenge=...` and `GET /v1/auth/callback` run ADR-0003's flow
   unchanged up to the point where the provider has vouched for the user and the account is
   admitted. The challenge travels in `pending_auths`. The callback then mints no session and sets
   no session cookie: it answers a page, **"Sign in to the Beam app?"**, holding a ticket.
3. The page posts the ticket to `POST /v1/auth/app/confirm` (`confirmAppLogin`), which uses it up
   and redirects to `net.justinchung.beam://sign-in?code=...`.
4. The app exchanges the code and the verifier at `POST /v1/auth/app/token` (`exchangeAppLogin`)
   for the session a browser would have been given, and presents it as `__Host-beam_session`.

The ticket lasts ten minutes and the code one. Each is 256 random bits, is stored only as its
SHA-256 in `app_logins`, and is deleted by the request that presents it. A code presented with the
wrong verifier is used up too, and is recorded in the admin log.

### Decision log

- **D613-1 -- a code, not the session, in the link.** Links reach whichever app claimed the scheme,
  and may be logged. A code without its verifier is worth nothing.
- **D613-2 -- the return address is a constant.** No request names one, so there is nothing to
  validate and nothing to point elsewhere. `redirect` keeps accepting same-origin paths only, and
  the identity provider still redirects only to `/v1/auth/callback`.
- **D613-3 -- a private-use scheme, not a verified App Link.** An App Link needs a file on the
  server's own domain naming the app, and the app to name that domain when it is built. Beam's
  servers are their operators' own, so neither can be done. Any app can therefore register the
  scheme too, which D613-1 and D613-4 answer.
- **D613-4 -- the user confirms before a code exists.** The verifier stops an app that *intercepts*
  another's sign-in. It does not stop one that *starts its own*: with a provider session already in
  the browser, that would finish without a tap. The page says who is signing in and what to do if
  they did not ask to. Rejected: going straight to the app, which saves a tap and loses that
  protection. Chrome also opens an app from a page only after a tap.
- **D613-5 -- the page carries its own `Content-Security-Policy`.** Chrome applies `form-action` to
  the redirect that follows a form, so the policy must name the app's scheme. The operator's
  `BEAM_CONTENT_SECURITY_POLICY` is not applied to this one page; the
  callback's other answers carry it like any response.
- **D613-6 -- a server trusted by its fingerprint keeps the WebView.** The system browser knows
  nothing of a certificate the user accepted in Beam, and would show its own warning. So does a
  server too old for `startAppLogin`, and a device with no browser that supports Custom Tabs. The
  default browser is used if it does, otherwise another installed one that does. A
  certificate from an authority installed in Android, and a client certificate
  ([#562](https://github.com/justin13888/beam/issues/562)), work in the browser, which asks for the
  client certificate itself.
- **D613-7 -- `startAppLogin` stores nothing and is outside the auth rate budget.** It only checks
  the challenge's form. The login it leads to, the confirmation and the exchange are in that budget.
- **D613-8 -- Apple uses the same four operations, through `ASWebAuthenticationSession`.** The
  session claims the scheme while it runs, so the app registers none. It shares the browser's
  cookies, so a sign-in the user already has at the provider counts. The `WKWebView` stays for the
  two servers D613-6 names, and accepts a certificate the user accepted by the core's own rule. A
  certificate from an authority installed on the device works in the browser here too, and needs no
  pin ([#631](https://github.com/justin13888/beam/issues/631)). A server pinned before its authority
  was installed keeps the `WKWebView` until the user removes it or forgets its certificates.

## Consequences

- A provider that accepts only passkeys and offers no device grant can be used from an Android
  phone, an iPhone, an iPad or a Mac.
- Signing in takes one more tap, and the browser stays signed in at the identity provider, as it
  would after any website's login. Beam's own web session in that browser is neither made nor
  changed.
- The phone's browser, not only the app, must now reach the server and the identity provider and
  trust their certificates.
- Another app on the device can still show this page. A user who presses Continue without having
  asked to sign in gives that app a session, which they can revoke from their sessions.
