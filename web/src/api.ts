import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";
export type Row = Record<string, any>;
export async function request(url: string, options?: RequestInit) {
  const r = await fetch(url, options);
  if (r.status === 401) {
    location.href = "/auth/login?return_to=" + encodeURIComponent(location.pathname + location.search);
    throw Error("Sign in required");
  }
  const body = await r.json();
  if (!r.ok) throw Error(body.error || r.statusText);
  return body;
}
export function api(op: string, value: Row = {}, ticket = "") {
  return request((ticket ? "/transfer/" : "/api/") + op, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...(ticket ? { Authorization: "Bearer " + ticket } : {}) },
    body: JSON.stringify(value),
  });
}
async function hash(file: File) {
  const h = sha256.create();
  const reader = file.stream().getReader();
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    h.update(value);
  }
  return bytesToHex(h.digest());
}
export async function upload(data: Row, files: File[], progress: (v: number) => void) {
  if (!files.length) throw Error("Select at least one file");
  const manifest = await Promise.all(
    files.map(async (f) => ({
      path: f.name,
      size: f.size,
      modified: new Date(f.lastModified).toISOString(),
      sha256: await hash(f),
    })),
  );
  const t = data.resume ? await api("resume", { id: data.resume }) : await api("prepare_upload", data);
  const transfer =
    t.status === "pending"
      ? await api("manifest", { files: manifest }, t.ticket)
      : await api("status", {}, t.ticket);
  const total = files.reduce((n, f) => n + f.size, 0);
  let sent = 0;
  for (const [i, item] of transfer.files.entries()) {
    const idx = manifest.findIndex((f) => f.path === item.path && f.sha256 === item.sha256);
    const file = files[idx];
    if (!file) throw Error("Select the original files again");
    for (let offset = 0, n = 1; offset < item.size; offset += item.part_size, n++) {
      const blob = file.slice(offset, offset + item.part_size);
      if (!item.done && !item.parts[n]) {
        const r = await fetch("/transfer/files/" + i + "/" + n, {
          method: "PUT",
          body: blob,
          headers: { Authorization: "Bearer " + t.ticket },
        });
        if (!r.ok) throw Error("Transfer stopped. Resume it on the Transfers page.");
      }
      sent += blob.size;
      progress((sent * 100) / total);
    }
  }
  return api("finish", {}, t.ticket);
}
export function tree(files: Row[]) {
  type Node = { id: string; label: string; children?: Node[] };
  const items: Node[] = [];
  for (const file of files) {
    let nodes = items,
      prefix = "";
    const parts = file.path.split("/");
    for (const [i, label] of parts.entries()) {
      prefix += label;
      let item = nodes.find((x) => x.id === prefix);
      if (!item) {
        item = { id: prefix, label };
        nodes.push(item);
      }
      if (i < parts.length - 1) {
        item.children ??= [];
        nodes = item.children;
        prefix += "/";
      }
    }
  }
  return items;
}
