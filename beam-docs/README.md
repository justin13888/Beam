# Beam Docs

This is documentation website for Beam project.

## Development

### Start development server

```bash
bun install
bun dev
```

Development server running at <http://localhost:4321/>

### Build for production

```bash
bun run build
```

### Preview

```bash
bun run build
bun run preview
```

If wrangler stops at a deploy configuration in `.wrangler/deploy/config.json`, a build from before the
Cloudflare adapter was removed left it behind. Delete `beam-docs/.wrangler/deploy`; no build writes it now.

### Deploy to Cloudflare Pages

A release deploys the site itself, given the repository secrets `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`; without them it warns and deploys nothing
([ADR-0009](../docs/architecture/decisions/ADR-0009-release-engineering.md)). To build and deploy by hand:

```bash
bun run deploy
```

To check that the live site serves the privacy policy, which Google Play's listing links to:

```bash
mise run docs:check-live
```
