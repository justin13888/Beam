#!/bin/sh
# Sign images as a release rehearsal does, and check that the signatures mean
# something: the signed ones verify, and against another key, or for another
# image, they do not.
#
#   scripts/rehearse-signing.sh IMAGE@DIGEST...
#
# A release signs with GitHub's word for its workflow (ADR-0009), which a
# rehearsal must not have: with it, unmerged code could sign as Beam. So this
# signs with a key made here and thrown away, and records nothing in public. The
# keyless identity itself is first used by a release, which verifies its own
# signature before it moves `latest`.
set -eu

cosign() { mise exec aqua:sigstore/cosign@3.1.7 -- cosign "$@"; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export COSIGN_PASSWORD=rehearsal COSIGN_YES=true
for key in signer stranger; do
    (cd "$work" && cosign generate-key-pair --output-key-prefix "$key" 2> /dev/null)
done
echo '{"buildDefinition":{"buildType":"rehearsal"},"runDetails":{"builder":{"id":"rehearsal"}}}' > "$work/predicate.json"

verify() { # KEY IMAGE
    cosign verify-attestation --key "$work/$1.pub" --insecure-ignore-tlog=true \
        --allow-http-registry --type slsaprovenance1 "$2" > /dev/null 2>&1
}
for image in "$@"; do
    if verify signer "$image"; then
        echo "FAIL $image verifies before it is signed" >&2
        exit 1
    fi
    cosign attest --key "$work/signer.key" --use-signing-config=false --tlog-upload=false \
        --allow-http-registry --type slsaprovenance1 --predicate "$work/predicate.json" "$image"
    verify signer "$image" || { echo "FAIL $image does not verify once signed" >&2; exit 1; }
    if verify stranger "$image"; then
        echo "FAIL $image verifies against a key that did not sign it" >&2
        exit 1
    fi
    echo "ok   $image is signed, and only by its signer"
done
