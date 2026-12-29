# Security policy

## Reporting a vulnerability

**Please do not open a public issue, pull request or discussion about it.** Report it privately with
[GitHub's form](https://github.com/justin13888/beam/security/advisories/new). Only you and the maintainer can
read what you write there. The form needs a GitHub account.

Say as much of this as you can:

- the version (`GET /v1/health` shows it) or the commit, and which part: the server, the web app, the Android
  or Apple app, the images, or the Helm chart;
- what somebody could do with it, and what they need first, such as an account or a file in a library;
- the steps to see it, or a proof of concept;
- whether anybody else knows, and whether you plan to publish.

Test only on a server of your own. Never include somebody else's data, sessions or media.

## What happens next

Beam is maintained by one person, so these are aims and not promises:

- **Within 7 days**, a reply that says whether the report is understood and accepted. If you hear nothing by
  then, add a comment to the report.
- **At least every 14 days** after that, how the fix is going.
- **A fix before the details.** They are published together with the release that has the fix, or after 90 days
  if there is none by then. Another date can be agreed with you.

You are credited in the advisory unless you ask not to be. There is no bug bounty.

## Versions that get fixes

| Version | Fixes |
|---|---|
| The newest [release](https://github.com/justin13888/beam/releases), candidates included | Yes, in the next release |
| Any older release | No. Upgrade to the newest |

Until there is a final release, the newest candidate is the newest release.

## How fixes are announced

Each fixed vulnerability gets a [security advisory](https://github.com/justin13888/beam/security/advisories), which
names the versions affected and the one to install, and is mentioned in that release's notes. To hear of
them, choose **Watch → Custom → Security alerts** and **Releases** on the repository. With
`BEAM_RELEASE_CHECK_ENABLED=true`, Beam also tells its administrators when there is a newer release.

Before you install a release, you can
[verify that this repository built it](docs/operations/deployment.md#verify-a-release).

## What Beam defends against

[The security architecture](docs/architecture/security.md) describes sign-in, sessions and media links, what is
defended against, and the risks that remain. A weakness it already names is still worth reporting if you can
do more with it than it says.
