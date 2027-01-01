import type { Row } from "./api";
export const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
export const date = (v: any) => (v ? new Date(typeof v === "number" ? v * 1000 : v).toLocaleString() : "—");
export const pretty = (v: any) => JSON.stringify(v, null, 2);
export const fields = (v: Row) =>
  Object.entries(v)
    .filter(([, x]) => x != null && x !== "" && !(typeof x === "object" && !Object.keys(x).length))
    .map(([term, x]) => ({
      term: (term[0]!.toUpperCase() + term.slice(1)).replaceAll("_", " "),
      description: Array.isArray(x) && x.every((i) => typeof i === "string")
        ? x.join(", ")
        : typeof x === "object"
          ? pretty(x)
          : /^\d{4}-\d\d-\d\dT/.test(String(x))
            ? date(x)
            : String(x),
    }));
export const count = (n: number, word: string) => n.toLocaleString("en") + " " + word + (n === 1 ? "" : "s");
export const total = (files: Row[]) => files.reduce((n, f) => n + (f.size || 0), 0);
export const artifactUrl = (id: string) => "/artifacts?artifact=" + encodeURIComponent(id);
