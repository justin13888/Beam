#!/bin/sh
# Push the image builds a release made as files, and print where each one is.
#
#   scripts/push-builds.sh DIRECTORY NAMESPACE
#
# DIRECTORY holds one OCI archive per build, NAME_ARCH.tar. Each becomes
# NAMESPACE/NAME@DIGEST, its digest unchanged and with no tag, for the caller to
# join. Needs skopeo, which a GitHub runner has, and which uses docker's login.
set -eu

case "$2" in
    localhost:*) tls=false ;;
    *) tls=true ;;
esac
for archive in "$1"/*.tar; do
    name=$(basename "$archive" .tar)
    digest=$(skopeo inspect --raw "oci-archive:$archive" | sha256sum | cut -d' ' -f1)
    build=$2/${name%_*}@sha256:$digest
    # A rehearsal's registry can take a moment to listen.
    skopeo copy --all --preserve-digests --retry-times 5 --dest-tls-verify="$tls" \
        "oci-archive:$archive" "docker://$build" >&2
    echo "$build"
done
