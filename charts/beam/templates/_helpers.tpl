{{/*
The chart name, overridable.
*/}}
{{- define "beam.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
The fully qualified release name. Truncated to 63 characters (the DNS label
limit), and with room left for the "-web" suffix the web client's objects add.
*/}}
{{- define "beam.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 59 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 59 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 59 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "beam.webFullname" -}}
{{- printf "%s-web" (include "beam.fullname" .) }}
{{- end }}

{{- define "beam.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "beam.labels" -}}
helm.sh/chart: {{ include "beam.chart" . }}
app.kubernetes.io/name: {{ include "beam.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels. The component label keeps the server's and the web client's
selectors disjoint.
*/}}
{{- define "beam.selectorLabels" -}}
app.kubernetes.io/name: {{ include "beam.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: server
{{- end }}

{{- define "beam.webSelectorLabels" -}}
app.kubernetes.io/name: {{ include "beam.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: web
{{- end }}

{{- define "beam.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "beam.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
The server and web client images. An empty tag is the one release.yml pushes
both images under for the release this chart was published with, so a chart and
its images move together.
*/}}
{{- define "beam.image" -}}
{{- printf "%s:%s" .Values.image.repository (include "beam.imageTag" (list . .Values.image.tag)) }}
{{- end }}

{{- define "beam.webImage" -}}
{{- printf "%s:%s" .Values.web.image.repository (include "beam.imageTag" (list . .Values.web.image.tag)) }}
{{- end }}

{{- define "beam.imageTag" -}}
{{- $root := index . 0 }}
{{- default (printf "v%s" $root.Chart.AppVersion) (index . 1) }}
{{- end }}

{{/*
extraCA, in three parts every pod that opens a TLS connection of its own
includes: the volume holding only the certificate, its mount, and the variables
that make the server image's programs trust it beside the public CAs.

SSL_CERT_FILE and SSL_CERT_DIR are read together by the server's TLS stack
(rustls-native-certs), and naming either replaces its built-in search, so the
image's own bundle is named beside the extra one. PGSSLROOTCERT is the
PostgreSQL driver's (sqlx), which adds it to its own roots and consults it only
under sslmode=verify-ca or verify-full.

The mount is the whole directory rather than a subPath, so a rotated
certificate reaches a running pod.
*/}}
{{- define "beam.extraCaEnabled" -}}
{{- if or .Values.extraCA.existingSecret .Values.extraCA.existingConfigMap }}true{{ end }}
{{- end }}

{{- define "beam.extraCaFile" -}}
/etc/beam/extra-ca/ca.crt
{{- end }}

{{- define "beam.extraCaEnv" -}}
- name: SSL_CERT_FILE
  value: /etc/ssl/certs/ca-certificates.crt
- name: SSL_CERT_DIR
  value: {{ include "beam.extraCaFile" . | dir }}
- name: PGSSLROOTCERT
  value: {{ include "beam.extraCaFile" . }}
{{- end }}

{{- define "beam.extraCaMount" -}}
- name: extra-ca
  mountPath: {{ include "beam.extraCaFile" . | dir }}
  readOnly: true
{{- end }}

{{- define "beam.extraCaVolume" -}}
- name: extra-ca
  {{- if .Values.extraCA.existingSecret }}
  secret:
    secretName: {{ .Values.extraCA.existingSecret }}
  {{- else }}
  configMap:
    name: {{ .Values.extraCA.existingConfigMap }}
  {{- end }}
    items:
      - key: {{ .Values.extraCA.key }}
        path: ca.crt
{{- end }}

{{/*
The Secret the chart creates for values given inline (database.url,
oidc.clientSecret, tmdb.apiToken, tvdb.apiKey, tvdb.pin, telemetry.url,
stacks.linkKey).
*/}}
{{- define "beam.secretName" -}}
{{- include "beam.fullname" . }}
{{- end }}

{{/*
The secretKeyRef behind BEAM_DATABASE_URL. The server and the migration Job
both read it from here, so they can never point at different databases.
*/}}
{{- define "beam.databaseUrlSecretKeyRef" -}}
{{- if .Values.database.existingSecret }}
name: {{ .Values.database.existingSecret }}
key: {{ .Values.database.existingSecretKey }}
{{- else }}
name: {{ include "beam.secretName" . }}
key: database-url
{{- end }}
{{- end }}

{{/*
The pod securityContext of every pod that runs the server image: the image's
`appuser`, which owns /data in the image. Fixed, not a value; media access is
widened with supplemental groups instead. `check:chart-invariants` fails if
the server's supplemental groups are not what values set, or if the migration
Job's pod differs from the server's.
*/}}
{{- define "beam.podSecurityContext" -}}
runAsNonRoot: true
runAsUser: 1000
runAsGroup: 1000
fsGroup: 1000
fsGroupChangePolicy: OnRootMismatch
{{- with .Values.server.podSecurityContext.supplementalGroups }}
# Groups the library media is readable by (a NAS `media` group).
supplementalGroups:
  {{- toYaml . | nindent 2 }}
{{- end }}
seccompProfile:
  type: RuntimeDefault
{{- end }}

{{/*
The container securityContext of every container that runs the server image.
*/}}
{{- define "beam.containerSecurityContext" -}}
allowPrivilegeEscalation: false
readOnlyRootFilesystem: true
capabilities:
  drop: ["ALL"]
{{- end }}

{{/*
The NetworkPolicy egress rules every pod running the server image needs: DNS
(unless networkPolicy.egress.dns is off) and PostgreSQL.
*/}}
{{- define "beam.databaseEgress" -}}
{{- $egress := .Values.networkPolicy.egress }}
{{- if $egress.dns }}
- ports:
    - port: 53
      protocol: UDP
    - port: 53
      protocol: TCP
{{- end }}
- ports:
    - port: {{ $egress.database.port | int }}
      protocol: TCP
  {{- with $egress.database.to }}
  to:
    {{- toYaml . | nindent 4 }}
  {{- end }}
{{- end }}

{{- define "beam.dataClaimName" -}}
{{- default (printf "%s-data" (include "beam.fullname" .)) .Values.persistence.data.existingClaim }}
{{- end }}

{{/*
BEAM_SERVER_URL and BEAM_WEB_URL, without the trailing slash the schema allows:
the OIDC redirect URI is the first with a path appended. The web client's is
the public URL unless it is served from another origin.
*/}}
{{- define "beam.publicUrl" -}}
{{- .Values.server.publicUrl | trimSuffix "/" }}
{{- end }}

{{- define "beam.webUrl" -}}
{{- default (include "beam.publicUrl" .) (.Values.server.webUrl | trimSuffix "/") }}
{{- end }}

{{/*
BEAM_RATE_LIMIT_TRUST_FORWARDED_FOR: explicit, else whether an ingress is the
only way in -- an ingress, and a ClusterIP Service that clients cannot reach
directly. A NodePort or LoadBalancer Service would let a client forge the
header and pick its own rate-limit bucket.
*/}}
{{- define "beam.trustForwardedFor" -}}
{{- if kindIs "bool" .Values.rateLimit.trustForwardedFor }}
{{- .Values.rateLimit.trustForwardedFor }}
{{- else }}
{{- and .Values.ingress.enabled (eq .Values.service.type "ClusterIP") }}
{{- end }}
{{- end }}

{{/*
The server pod's terminationGracePeriodSeconds: BEAM_SHUTDOWN_TIMEOUT_SECS plus
a margin for the process to exit after draining, so the kubelet's SIGKILL never
cuts a drain short.
*/}}
{{- define "beam.terminationGracePeriodSeconds" -}}
{{- add (int .Values.server.shutdownTimeoutSeconds) 15 }}
{{- end }}

{{/*
Volume source kinds with no readOnly field that are still safe as a library:
the kubelet never applies fsGroup to them and never writes to them. Every other
kind the schema accepts has a readOnly field, which the chart forces true.
*/}}
{{- define "beam.readOnlyWithoutFlag" -}}
{{- list "hostPath" "image" | toJson }}
{{- end }}

{{/*
BEAM_LIBRARIES: every library under `libraries`, declared to the server at the
path the chart mounts it on, so the server creates each one missing at boot.
*/}}
{{- define "beam.libraryDeclarations" -}}
{{- $declared := list }}
{{- range .Values.libraries }}
{{- $declared = append $declared (dict "name" .name "path" (printf "/videos/%s" .name)) }}
{{- end }}
{{- toJson $declared }}
{{- end }}

{{/*
Fail rendering on combinations the schema cannot express, so `helm template`
refuses them as well as `helm install`.
*/}}
{{- define "beam.validate" -}}
{{- if gt (int .Values.replicaCount) 1 }}
{{- fail (printf "replicaCount is %d, but Beam runs at most one server replica: the indexer, enrichment worker and filesystem watcher are not leader-elected, rate limits are in process, and the media-grant key is per process. Scaling out is unsupported, not untested; see docs/architecture/decisions/ADR-0018-kubernetes-helm-chart.md" (int .Values.replicaCount)) }}
{{- end }}
{{- if not .Values.server.publicUrl }}
{{- fail "server.publicUrl is required: the externally reachable origin of the Beam API, e.g. https://beam.example.com" }}
{{- end }}
{{- if and .Values.database.url .Values.database.existingSecret }}
{{- fail "set only one of database.url and database.existingSecret" }}
{{- end }}
{{- if not (or .Values.database.url .Values.database.existingSecret) }}
{{- fail "database.url or database.existingSecret is required: Beam needs an external PostgreSQL" }}
{{- end }}
{{- if and .Values.migrations.job.enabled (not .Values.database.existingSecret) }}
{{- fail "migrations.job.enabled requires database.existingSecret: the Job is a pre-install hook, which runs before the Secret the chart creates for database.url exists" }}
{{- end }}
{{- if and .Values.extraCA.existingSecret .Values.extraCA.existingConfigMap }}
{{- fail "set only one of extraCA.existingSecret and extraCA.existingConfigMap" }}
{{- end }}
{{- with .Values.stacks }}
{{- if and .linkKey .existingSecret }}
{{- fail "set only one of stacks.linkKey and stacks.existingSecret" }}
{{- end }}
{{- $key := or .linkKey .existingSecret }}
{{- if and (or .url .serverUrl .fingerprint .allowHttp $key) (not (and .url .fingerprint $key)) }}
{{- fail "stacks needs url, fingerprint and one of linkKey and existingSecret, or none of its values: beam-server refuses to start with part of them" }}
{{- end }}
{{- if and (not .allowHttp) (or (hasPrefix "http://" .url) (hasPrefix "http://" .serverUrl)) }}
{{- fail "stacks.url and stacks.serverUrl must be https:// unless stacks.allowHttp is true, which is only for a network that encrypts by itself" }}
{{- end }}
{{- end }}
{{- $names := dict }}
{{- range .Values.libraries }}
{{- if hasKey $names .name }}
{{- fail (printf "libraries: %q is listed twice; each library needs its own name" .name) }}
{{- end }}
{{- $_ := set $names .name true }}
{{- end }}
{{- range $object := list "serviceMonitor" "prometheusRule" "grafanaDashboard" }}
{{- if and (get $.Values.metrics $object).enabled (not $.Values.metrics.enabled) }}
{{- fail (printf "metrics.%s.enabled needs metrics.enabled: without it /metrics answers 503" $object) }}
{{- end }}
{{- end }}
{{- end }}

{{/*
The PromQL label matchers that pick out this release's series: the `namespace`
and `service` target labels the ServiceMonitor gives everything it scrapes.
*/}}
{{- define "beam.metricsSelector" -}}
namespace="{{ .Release.Namespace }}",service="{{ include "beam.fullname" . }}"
{{- end }}
