#!/bin/sh
# check:migrations-immutable -- a migration a release shipped never changes (#563).
#
# sea-orm records an applied migration by name alone. Editing one a release
# shipped therefore changes nothing on a database that release migrated, while a
# fresh database gets the new version: two schemas under one ledger, and the next
# migration written against either breaks on the other. Removing or renaming one
# is worse: Beam refuses to start on a database whose ledger names a migration it
# does not have. A fix to a shipped migration is a new migration.
#
# So, against the newest release tag this checkout descends from:
#
#   * every beam-migration/src/m*.rs the tag has is here, byte for byte;
#   * the migrations the tag registers are the first ones registered here, in
#     the same order, so whatever is new comes after everything shipped.
#
# With no release tag nothing has shipped, and the check passes saying so. The
# working tree is what is compared, so an uncommitted edit fails too. CI checks
# out with `fetch-depth: 0`: a shallow clone has no tags, and one is refused
# rather than passed.
set -eu

if ! release=$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2> /dev/null); then
    if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
        echo "FAIL: a shallow clone cannot say what the latest release shipped; fetch the history and tags" >&2
        exit 1
    fi
    echo "ok: no release tag yet, so no migration has shipped"
    exit 0
fi

status=0
changed=$(git diff --name-status --no-renames --diff-filter=a "$release" -- 'beam-migration/src/m[0-9]*.rs')
if [ -n "$changed" ]; then
    echo "FAIL: $release shipped these migrations, and they changed since (M) or are gone (D):" >&2
    echo "$changed" >&2
    status=1
fi

registered() {
    sed -n 's/^ *Box::new(\(m[0-9][a-z0-9_]*\)::Migration),$/\1/p'
}
shipped=$(git show "$release:beam-migration/src/lib.rs" | registered)
if [ -z "$shipped" ]; then
    echo "FAIL: found no registered migration in beam-migration/src/lib.rs at $release" >&2
    exit 1
fi
count=$(echo "$shipped" | wc -l)
if [ "$(registered < beam-migration/src/lib.rs | head -n "$count")" != "$shipped" ]; then
    echo "FAIL: the first $count migrations registered in beam-migration/src/lib.rs are not the ones $release shipped, in order" >&2
    status=1
fi

if [ "$status" -ne 0 ]; then
    echo "A shipped migration is immutable: restore it, and put the change in a new migration (beam-migration/README.md)." >&2
    exit 1
fi
echo "ok: all $count migrations $release shipped are unchanged and still come first"
