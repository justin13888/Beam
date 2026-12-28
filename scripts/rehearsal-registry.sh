#!/bin/sh
# Serve a release rehearsal's images from a registry on this machine's port
# 5000, where its later steps join, sign and install them: nothing a rehearsal
# builds is pushed anywhere else.
#
#   scripts/rehearsal-registry.sh DIRECTORY
#
# DIRECTORY holds one OCI archive per build, NAME_ARCH.tar, which becomes
# localhost:5000/NAME:ARCH with its digest unchanged. Needs docker and skopeo,
# both of which a GitHub runner has.
set -eu

docker run --detach --rm --name rehearsal-registry --publish 127.0.0.1:5000:5000 \
    docker.io/registry:3@sha256:b16f50434f3fc0f545c4b340b166b0d80f229c027859729bff1407396d006586 > /dev/null
for archive in "$1"/*.tar; do
    build=$(basename "$archive" .tar)
    # Its first request can come before the registry listens.
    skopeo copy --all --preserve-digests --retry-times 5 --dest-tls-verify=false \
        "oci-archive:$archive" "docker://localhost:5000/${build%_*}:${build##*_}"
done
