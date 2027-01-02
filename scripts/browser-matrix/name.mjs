// What a result may be called, since it becomes results/<name>.json. Read by
// serve.mjs, which refuses a bad name before anything plays, and by report.mjs.
export const isResultName = (name) => /^[a-z0-9-]+$/.test(name ?? "");
