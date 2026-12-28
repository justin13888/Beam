// The Helm chart's bill of materials, in SPDX: the chart, and each image it can
// install, on stdout.
//
//   bun scripts/chart-sbom.mjs SERVER_DIGEST WEB_DIGEST
//
// The digests are those of the release's own two images; the chart pins the one
// it takes from elsewhere.

const [server, web] = process.argv.slice(2);
const chart = Bun.YAML.parse(await Bun.file("charts/beam/Chart.yaml").text());
const values = Bun.YAML.parse(await Bun.file("charts/beam/values.yaml").text());

/** `image`, at `digest`, or at the one in its tag. */
function component({ repository, tag }, digest) {
    const [version, pinned] = tag ? tag.split("@") : [`v${chart.appVersion}`, undefined];
    const [algorithm, checksum] = (digest ?? pinned ?? "").split(":");
    if (algorithm !== "sha256" || !/^[0-9a-f]{64}$/.test(checksum ?? ""))
        throw new Error(`${repository}: no digest`);
    const name = repository.split("/").pop();
    return {
        SPDXID: `SPDXRef-image-${name}`,
        name: repository,
        versionInfo: version,
        downloadLocation: "NOASSERTION",
        checksums: [{ algorithm: "SHA256", checksumValue: checksum }],
        externalRefs: [
            {
                referenceCategory: "PACKAGE-MANAGER",
                referenceType: "purl",
                referenceLocator: `pkg:oci/${name}@sha256%3A${checksum}?repository_url=${repository}&tag=${version}`,
            },
        ],
    };
}

const images = [
    component(values.image, server),
    component(values.web.image, web),
    component(values.backup.image),
];
const self = "SPDXRef-chart";
console.log(
    JSON.stringify(
        {
            spdxVersion: "SPDX-2.3",
            dataLicense: "CC0-1.0",
            SPDXID: "SPDXRef-DOCUMENT",
            name: `${chart.name}-${chart.version}`,
            documentNamespace: `https://github.com/justin13888/Beam/charts/${chart.name}-${chart.version}-${server.slice(7, 19)}`,
            creationInfo: {
                created: new Date().toISOString().replace(/\.\d+Z$/, "Z"),
                creators: ["Tool: beam-chart-sbom"],
            },
            packages: [
                {
                    SPDXID: self,
                    name: chart.name,
                    versionInfo: chart.version,
                    downloadLocation: "NOASSERTION",
                },
                ...images,
            ],
            relationships: [
                ["SPDXRef-DOCUMENT", "DESCRIBES", self],
                ...images.map((image) => [self, "DEPENDS_ON", image.SPDXID]),
            ].map(([spdxElementId, relationshipType, relatedSpdxElement]) => ({
                spdxElementId,
                relationshipType,
                relatedSpdxElement,
            })),
        },
        null,
        2,
    ),
);
