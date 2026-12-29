# Beam Migrations

`sea-orm-migration`-based schema migrations for beam's Postgres database. Migrations run in
order and are additive by file name (`m<timestamp>_<description>.rs`); see
[`docs/architecture/components.md`](../docs/architecture/components.md) and
[`docs/architecture/data-model.md`](../docs/architecture/data-model.md) for the current schema
and its invariants.

Requires `DATABASE_URL` to be set. This CLI reads `sea-orm-migration`'s own `DATABASE_URL`, not
the `BEAM_DATABASE_URL` that `beam-server` reads
([`docs/operations/configuration.md`](../docs/operations/configuration.md)); point both at the same
database.

```sh
# Apply all pending migrations
cargo run -p beam-migration -- up

# Roll back the most recent migration
cargo run -p beam-migration -- down

# Check migration status
cargo run -p beam-migration -- status
```

`up` applies the pending batch all-or-nothing, the same way `beam-server` does at startup
(`up_all_or_nothing` in `src/lib.rs`): if any migration fails, none of the batch is committed.

## A shipped migration is immutable

Once a release has shipped a migration, its file never changes, and it is never renamed, removed or
reordered. A database records an applied migration by name alone, so an edit reaches fresh databases
and no upgraded one, and Beam refuses to start on a ledger naming a migration it does not have. Fix a
shipped migration with a new one. `mise run check:migrations-immutable` holds the tree to the latest
release tag, in `mise run ci`, the pre-push hook and CI; a migration no release has shipped is free to
change.

A new migration may still be destructive while Beam is pre-1.0 (the OIDC cutover, for one, drops
`users.password_hash` and `username`). It runs on databases people keep, so carry over what they would
miss, and say in the release notes what is lost. `down` is for development: the supported way back
from an upgrade is
[restoring the dump taken before it](../docs/operations/deployment.md#database-migrations).

### The stored release

`tests/fixtures/v0.2.0-rc.1.sql` is the schema and ledger the first release leaves behind.
`mise run rust:test:pg` loads it, adds data, applies everything newer, and compares the result with a
fresh database's schema (`tests/pg_integration/stored_release.rs`). Every later release is a point on
that same path, so the file is not replaced for each one, and once that release is tagged it never
changes.

Until then, changing an existing migration makes that test fail, and the file has to be written again.
With an empty database `release` in a PostgreSQL 18 whose superuser is `beam`, and `pg_dump` 18:

```sh
export DATABASE_URL=postgres://beam:$POSTGRES_PASSWORD@localhost:5432/release
cargo run -p beam-migration -- up
f=beam-migration/tests/fixtures/v0.2.0-rc.1.sql
{ head -n 2 $f
  { pg_dump --schema-only --no-owner --no-privileges "$DATABASE_URL"
    pg_dump --data-only --inserts --table=seaql_migrations "$DATABASE_URL"
  } | sed -E '/^(--|SET |SELECT pg_catalog|\\)/d; s/public\.//g; s/^(INSERT .*), [0-9]+\);/\1, 0);/' | cat -s
} > $f.new && mv $f.new $f
```
