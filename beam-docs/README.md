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
bun run preview
```

### Deploy to Cloudflare Pages

A release deploys the site itself, given the repository secrets `CLOUDFLARE_API_TOKEN` and
`CLOUDFLARE_ACCOUNT_ID`; without them it warns and deploys nothing
([ADR-0009](../docs/architecture/decisions/ADR-0009-release-engineering.md)). The script for deploying by
hand does not work with the current build
([#618](https://github.com/justin13888/Beam/issues/618)):

```bash
bun run deploy
```

To check that the live site serves the privacy policy, which Google Play's listing links to:

```bash
mise run docs:check-live
```
