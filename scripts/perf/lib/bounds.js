// The bounds a run is held to, read from where they are recorded:
// NFR-308's table in docs/requirements/non-functional.md.
//
// There is no second copy. The table is the requirement, so the task reads
// it rather than restating it -- a bound changed in the document is the bound
// the next run enforces, and a bound a script asks for that the table does
// not hold fails the run before any load is sent.
//
// A row is `| \`name\` | limit | baseline | what it bounds |`; only the first
// two cells are read. Rows are taken from NFR-308's entry alone, up to the
// next requirement or heading.

// open() is init-context only, so the document is read once, as the script
// loads. run.sh passes its absolute path; the default is relative to this
// file, for a script run by hand from the checkout.
const DOC_PATH = __ENV.BEAM_PERF_BOUNDS_DOC || "../../../docs/requirements/non-functional.md";

/** Every bound NFR-308 records, by name. */
export function parseBounds(markdown) {
  const lines = markdown.split("\n");
  const start = lines.findIndex((line) => line.startsWith("- **NFR-308**"));
  if (start < 0) throw new Error("non-functional.md has no NFR-308 entry");
  const bounds = {};
  for (const line of lines.slice(start + 1)) {
    if (line.startsWith("- **NFR-") || line.startsWith("#")) break;
    const row = /^\s*\|\s*`([a-z0-9_]+)`\s*\|\s*([0-9.]+)\s*\|/.exec(line);
    if (!row) continue;
    if (row[1] in bounds) throw new Error(`NFR-308 records ${row[1]} twice`);
    bounds[row[1]] = Number(row[2]);
  }
  return bounds;
}

const BOUNDS = parseBounds(open(DOC_PATH));

/** The limit NFR-308 records for `name`; throws when it records none. */
export function bound(name) {
  if (!(name in BOUNDS)) {
    throw new Error(`NFR-308 in docs/requirements/non-functional.md records no bound ${name}`);
  }
  return BOUNDS[name];
}
