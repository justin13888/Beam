#!/bin/sh
# The Kubernetes smoke loop (#521): what `mise run k8s:smoke` runs.
#
# Proves on a real Kubernetes API that the Helm chart installs, runs its
# migration hook Job, serves, and survives `helm upgrade` -- the path FluxCD
# drives in production -- from an image built here, with no registry:
#
#   1. build beam-server/Containerfile with docker or podman
#   2. create a throwaway k3d cluster and import the image into it
#   3. install Postgres and Dex (charts/beam/k8s-smoke, compose's services as
#      manifests), both on TLS certificates a CA made for this run signed, then
#      the chart with charts/beam/ci/smoke-values.yaml: that CA in extraCA, the
#      issuer's name in hostAliases, migrations in the pre-install hook Job, the
#      API behind the ingress. Nothing else trusts the CA, so the migration Job
#      completing proves PostgreSQL's sslmode=verify-full, and a sign-in the
#      https issuer
#   4. run tests of the e2e-server tier against the ingress, in the tier's
#      deployed mode (beam-test-support/src/e2e/stack.rs), and one backup Job,
#      whose pg_dump has to trust the same CA
#   5. `helm upgrade` with a changed pod annotation, check the Deployment
#      rolled to a new pod, and sign in through it again
#   6. delete the cluster, whatever happened
#
# A failure anywhere is the script's exit status, with the pods, the
# migration Job's log and the server's log printed first.
#
# Needs a container runtime, k3d, kubectl and helm (mise provides the last
# three), openssl, the FFmpeg CLI with libx264 on PATH -- the tier renders its fixture
# media with it -- and the host ports 8000 and 5557 free. Docker is preferred
# where both are installed, as by check:ffmpeg-build, since it is what CI
# runs; BEAM_CONTAINER overrides. Under podman, k3d talks to podman's Docker
# API socket, which must already be running (`systemctl --user start
# podman.socket`) -- and rootless podman runs k3s only where the user's
# systemd slice delegates the cpuset controller, which a stock Fedora does
# not (k3s exits with "failed to find cpuset cgroup (v2)").
#
# BEAM_CONTAINER_CACHE_DIR, as check:ffmpeg-build reads it, is a buildx
# local cache to build from -- the ffmpeg-builder layers that job saves -- so
# the nightly job does not recompile FFmpeg. Read, never written: the cache
# is that job's to keep.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

cluster=${BEAM_K8S_SMOKE_CLUSTER:-beam-smoke}
namespace=beam-smoke
release=beam
image=beam.localhost/beam-server:k8s-smoke
values=charts/beam/ci/smoke-values.yaml
# Fixed by Dex's static client, which registers exactly
# http://localhost:8000/v1/auth/callback, and by smoke-values.yaml's
# server.publicUrl.
http_port=8000
# One fact in three places with charts/beam/k8s-smoke/dex.yaml (the Service's
# port) and smoke-values.yaml (oidc.issuer).
dex_port=5557
issuer="https://dex.beam.localhost:$dex_port/dex"
# smoke-values.yaml's one library: its name, and its hostPath on the node.
library=e2e
node_library=/srv/beam-e2e

# The tests run against the deployment, in this order. Only tests that need
# nothing of a server the suite starts itself -- its environment, a restart,
# its log or data directory, its database -- and whose assertions hold on a
# server earlier tests have used: every test here shares one server, one
# database and Dex's two accounts. The download test restricts the viewer to
# one library for good, so it runs last.
tests="
sign_in::the_browser_flow_signs_in_and_only_the_idp_makes_an_administrator
scan::a_scan_is_refused_to_a_user_outside_the_admin_group
preferences::language_preferences_are_stored_per_viewer_and_choose_the_subtitle_track
download::a_download_is_the_files_bytes_by_range_and_resumes_on_its_validator
"
# What is run again once the upgraded Deployment serves.
after_upgrade=sign_in::the_browser_flow_signs_in_and_only_the_idp_makes_an_administrator

engine=${BEAM_CONTAINER:-}
if [ -z "$engine" ]; then
    for candidate in docker podman; do
        if command -v "$candidate" > /dev/null 2>&1; then
            engine="$candidate"
            break
        fi
    done
fi
if [ -z "$engine" ]; then
    echo "k8s:smoke: no container runtime found -- install docker or podman, or set BEAM_CONTAINER." >&2
    exit 1
fi
if [ "$(basename "$engine")" = podman ] && [ -z "${DOCKER_HOST:-}" ]; then
    socket="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/podman/podman.sock"
    if [ ! -S "$socket" ]; then
        echo "k8s:smoke: k3d needs podman's API socket at $socket -- run \`systemctl --user start podman.socket\`, or set DOCKER_HOST." >&2
        exit 1
    fi
    export DOCKER_HOST="unix://$socket"
fi

work=$(mktemp -d)
library_dir="$work/library"
mkdir "$library_dir"
# The pod reads it as uid 1000, not as whoever runs this.
chmod 0755 "$work" "$library_dir"
# Never the user's own kubeconfig: the cluster is created without touching it,
# and every kubectl and helm here reads this one.
export KUBECONFIG="$work/kubeconfig"

cleanup() {
    k3d cluster delete "$cluster" > /dev/null 2>&1 || true
    # A test that failed mid-change leaves its tree sealed read-only.
    chmod -R u+w "$work" 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

kube() { kubectl --namespace "$namespace" "$@"; }

# What a failure needs to be diagnosed, printed before the cluster goes.
diagnose() {
    echo "k8s:smoke: $1; the cluster as it stands:" >&2
    kube get pods,jobs,persistentvolumeclaims,services,ingress,events -o wide >&2 || true
    echo "--- the migration Job's log (kept when it fails) ---" >&2
    kube logs "job/$release-migrate" --all-containers --tail=200 >&2 || true
    echo "--- the backup Job's log ---" >&2
    kube logs "job/$release-backup-smoke" --all-containers --tail=200 >&2 || true
    echo "--- the server's log ---" >&2
    kube logs "deployment/$release" --all-containers --tail=300 >&2 || true
    exit 1
}

# The server pod the Deployment runs now, by UID: a new pod is a new UID.
server_pod() {
    kube get pods \
        --selector "app.kubernetes.io/instance=$release,app.kubernetes.io/component=server" \
        --field-selector status.phase=Running \
        --output 'jsonpath={.items[*].metadata.uid}'
}

features="beam-server/e2e-server"
case "${BEAM_CARGO_FEATURES:-}" in
    *prebuilt-ffmpeg*) features="$features,beam-server/prebuilt-ffmpeg" ;;
    *vendored-ffmpeg*) features="$features,beam-server/vendored-ffmpeg" ;;
esac

# One test of the tier, against the deployment. `--exact` runs a test that
# does not exist as zero tests, which libtest calls a pass, so the count is
# checked too.
run_test() {
    log="$work/test.log"
    echo "== $1"
    # The tier plays the browser at Dex, so it needs the CA as well.
    if ! SSL_CERT_FILE="$tls/ca.crt" cargo test --package beam-server --features "$features" --test e2e_server -- \
        --exact "$1" > "$log" 2>&1; then
        cat "$log"
        diagnose "$1 failed"
    fi
    cat "$log"
    grep -q '^test result: ok\. 1 passed' "$log" || diagnose "$1 did not run exactly one test"
}

echo "== build $image with $engine"
set -- build --file beam-server/Containerfile --tag "$image" \
    --build-arg "BEAM_GIT_COMMIT=$(git rev-parse HEAD)"
if [ -n "${BEAM_CONTAINER_CACHE_DIR:-}" ]; then
    # buildx's container driver keeps what it builds to itself; --load hands
    # the image to the engine, where k3d imports it from. A cache that was
    # never saved is a cold build, not a failure.
    set -- buildx "$@" --load
    if [ -f "$BEAM_CONTAINER_CACHE_DIR/index.json" ]; then
        set -- "$@" --cache-from "type=local,src=$BEAM_CONTAINER_CACHE_DIR"
    else
        echo "k8s:smoke: no layer cache at $BEAM_CONTAINER_CACHE_DIR; building FFmpeg from scratch." >&2
    fi
fi
"$engine" "$@" .

# Compiled before the cluster exists, so its minutes are not spent with one
# running.
echo "== build the e2e-server tier"
cargo test --package beam-server --features "$features" --test e2e_server --no-run

# A CA of this run's own, and a certificate from it for each name a pod
# connects to: `issue NAME HOST` writes NAME.crt and NAME.key.
echo "== make the private CA"
tls="$work/tls"
mkdir "$tls"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Beam smoke CA" \
    -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -keyout "$tls/ca.key" -out "$tls/ca.crt" 2> /dev/null
issue() {
    openssl req -newkey rsa:2048 -nodes -subj "/CN=$2" \
        -keyout "$tls/$1.key" -out "$tls/$1.csr" 2> /dev/null
    printf 'basicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:%s\n' "$2" > "$tls/$1.ext"
    openssl x509 -req -in "$tls/$1.csr" -CA "$tls/ca.crt" -CAkey "$tls/ca.key" -CAcreateserial \
        -days 2 -extfile "$tls/$1.ext" -out "$tls/$1.crt" 2> /dev/null
}
postgres_host="postgres.$namespace.svc.cluster.local"
issue dex dex.beam.localhost
issue postgres "$postgres_host"

echo "== create the k3d cluster $cluster"
k3d cluster delete "$cluster" > /dev/null 2>&1 || true
# Loopback only, like compose's published Postgres port. The library
# directory is mounted into the node, where smoke-values.yaml's hostPath
# library finds it.
k3d cluster create "$cluster" \
    --kubeconfig-update-default=false \
    --kubeconfig-switch-context=false \
    --port "127.0.0.1:$http_port:80@loadbalancer" \
    --port "127.0.0.1:$dex_port:$dex_port@loadbalancer" \
    --volume "$library_dir:$node_library@server:0" \
    --wait --timeout 300s
k3d kubeconfig get "$cluster" > "$KUBECONFIG"
k3d image import "$image" --cluster "$cluster"

echo "== install Postgres and Dex"
kubectl create namespace "$namespace"
sed -e "s#^issuer: .*#issuer: $issuer#" \
    -e 's#^  http: 0\.0\.0\.0:5556$#  https: 0.0.0.0:5556\n  tlsCert: /etc/dex-tls/tls.crt\n  tlsKey: /etc/dex-tls/tls.key#' \
    dex/config.yaml > "$work/dex-config.yaml"
for line in "issuer: $issuer" "  https: 0.0.0.0:5556" "  tlsKey: /etc/dex-tls/tls.key"; do
    grep -qxF "$line" "$work/dex-config.yaml" ||
        { echo "k8s:smoke: dex/config.yaml has no line to turn into \"$line\"" >&2; exit 1; }
done
kube create configmap dex-config --from-file="config.yaml=$work/dex-config.yaml"
for server in dex postgres; do
    kube create secret tls "$server-tls" --cert="$tls/$server.crt" --key="$tls/$server.key"
done
kube create secret generic beam-smoke-ca --from-file="ca.crt=$tls/ca.crt"
database_password=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
kube create secret generic beam-database \
    --from-literal="password=$database_password" \
    --from-literal="url=postgres://beam:$database_password@$postgres_host:5432/beam?sslmode=verify-full"
kube apply --filename charts/beam/k8s-smoke/
for dependency in postgres dex; do
    kube rollout status "deployment/$dependency" --timeout=300s ||
        diagnose "$dependency did not become ready"
done

echo "== install the chart"
helm install "$release" charts/beam --namespace "$namespace" --values "$values" \
    --wait --timeout 10m || diagnose "helm install failed"
# The hook Job is deleted once it succeeds, so its own event is the proof it
# ran: autoMigrate is off, so the server is serving a schema the Job applied.
kube get events \
    --field-selector "involvedObject.kind=Job,involvedObject.name=$release-migrate,reason=Completed" \
    --output name | grep -q . || diagnose "the migration Job never completed"

export BEAM_E2E_SERVER_URL="http://localhost:$http_port"
export BEAM_E2E_LIBRARY_DIR="$library_dir"
export BEAM_E2E_LIBRARY="$library"
export BEAM_E2E_OIDC_ISSUER="$issuer"
for test in $tests; do
    run_test "$test"
done

echo "== back the database up"
kube create job "--from=cronjob/$release-backup" "$release-backup-smoke"
kube wait --for=condition=complete "job/$release-backup-smoke" --timeout=300s ||
    diagnose "the backup Job did not complete"

echo "== upgrade the chart"
before=$(server_pod)
[ -n "$before" ] || diagnose "no server pod is running before the upgrade"
helm upgrade "$release" charts/beam --namespace "$namespace" --values "$values" \
    --set-string "podAnnotations.beam\.k8s-smoke/revision=2" \
    --wait --timeout 10m || diagnose "helm upgrade failed"
kube rollout status "deployment/$release" --timeout=300s || diagnose "the upgraded Deployment did not roll out"
after=$(server_pod)
[ -n "$after" ] && [ "$after" != "$before" ] ||
    diagnose "the upgrade did not replace the server pod ($before, now $after)"
run_test "$after_upgrade"

echo "k8s:smoke: the chart installed, migrated, served, backed up and upgraded behind a private CA"
