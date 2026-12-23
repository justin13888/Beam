// Reading the Prometheus text the server's `/metrics` renders (NFR-408).

/**
 * The sum of every sample of `name` in `text` whose labels include each of
 * `labels`, or null when no sample matches. Summing is what a family split by
 * a label the caller does not name needs; a caller naming every label gets
 * the one sample.
 */
export function sample(text, name, labels = {}) {
  let total = null;
  for (const line of text.split("\n")) {
    if (line.startsWith("#")) continue;
    const match = /^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{([^}]*)\})?\s+(\S+)/.exec(line);
    if (!match || match[1] !== name) continue;
    const have = {};
    for (const pair of (match[3] || "").matchAll(/([a-zA-Z_][a-zA-Z0-9_]*)="((?:[^"\\]|\\.)*)"/g)) {
      have[pair[1]] = pair[2];
    }
    if (Object.entries(labels).some(([key, value]) => have[key] !== value)) continue;
    total = (total || 0) + Number(match[4]);
  }
  return total;
}
