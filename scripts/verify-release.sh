#!/bin/sh
# Check that what a release published was made by this repository's release
# workflow, run from master, and by nothing else: a branch or a pull request can
# change that workflow, so its name alone would not say the change was merged.
#
#   scripts/verify-release.sh oci://ghcr.io/justin13888/beam-server:vX.Y.Z
#   scripts/verify-release.sh oci://ghcr.io/justin13888/charts/beam:X.Y.Z
#   scripts/verify-release.sh ./compose.yaml
#
# It is one command, which docs/operations/deployment.md gives a user who has no
# checkout. The release runs this over each image and the chart it publishes.
set -eu
gh attestation verify "$1" --repo justin13888/Beam \
    --signer-workflow justin13888/Beam/.github/workflows/release-build.yml \
    --source-ref refs/heads/master
echo "ok   $1 was made by Beam's release workflow"
