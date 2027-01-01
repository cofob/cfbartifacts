import { raw, type Row } from "./api";

/** `path` goes to the server. `name` is the same path without a leading "./". */
export type Entry = { path: string; name: string; size: number; modified?: string; index?: number };
export type Source = {
  entries: Entry[];
  /** Most files in one download. */
  limit: number;
  readonly?: boolean;
  /** Direct link to the bytes, if the browser can download them without a script. */
  href?: (e: Entry) => string;
  read: (e: Entry, signal: AbortSignal) => Promise<{ blob: Blob; truncated: boolean }>;
  save: (list: Entry[], zip: string, progress: (n: number) => void, signal: AbortSignal) => Promise<void>;
};
export const PREVIEW_BYTES = 1024 * 1024;
export const IMAGE_BYTES = 25 * 1024 * 1024;

const images: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  avif: "image/avif",
  bmp: "image/bmp",
  ico: "image/x-icon",
};
const binary = new Set(
  (
    "zip gz tgz bz2 xz zst tzst 7z rar tar jar war apk ipa deb rpm dmg iso img bin exe dll so dylib a o class " +
    "wasm pyc mp3 m4a flac ogg opus wav mp4 mkv mov avi webm pdf doc docx xls xlsx ppt pptx odt ods epub " +
    "ttf otf woff woff2 sqlite sqlite3 db snar gpg pgp age kdbx parquet npy npz pt onnx safetensors gguf stl glb psd heic tiff tif"
  ).split(" "),
);
export const base = (path: string) => path.split("/").pop() || path;
const extension = (path: string) => /\.([^.]+)$/.exec(base(path))?.[1]?.toLowerCase() || "";
export const isArchive = (path: string) => /\.(tar\.zst|tzst)$/i.test(path);
export const imageType = (path: string) => images[extension(path)];
/** Unknown types count as text. The preview checks the bytes before it shows them. */
export const canPreview = (e: Entry) =>
  imageType(e.name) ? e.size <= IMAGE_BYTES : !binary.has(extension(e.name));

const entry = (f: Row, index?: number): Entry => ({
  path: f.path,
  name: f.path.replace(/^(\.\/)+/, ""),
  size: f.size || 0,
  modified: f.modified,
  index,
});

function click(href: string, name: string) {
  const a = document.createElement("a");
  a.href = href;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
}

/** Files that are separate objects in the storage. */
export function stored(artifact: string, version: Row): Source {
  const href = (e: Entry) => "/file/" + artifact + "/" + version.id + "/" + e.index;
  return {
    entries: version.files.map(entry),
    limit: 50,
    href,
    async read(e, signal) {
      const truncated = !imageType(e.name) && e.size > PREVIEW_BYTES;
      const headers: HeadersInit = truncated ? { Range: "bytes=0-" + (PREVIEW_BYTES - 1) } : {};
      return { blob: await (await raw(href(e), { headers, signal })).blob(), truncated };
    },
    async save(list, _zip, _progress, signal) {
      for (const [i, e] of list.entries()) {
        // Browsers drop downloads that start at the same moment.
        if (i) await new Promise((resolve) => setTimeout(resolve, 400));
        signal.throwIfAborted();
        click(href(e), base(e.name));
      }
    },
  };
}

/** Files inside a .tar.zst archive. Without `archive` the version itself is the archive. */
export async function packed(artifact: string, version: string, archive: string): Promise<Source> {
  const target = { artifact, version, ...(archive ? { archive } : {}) };
  const post = async (op: string, body: Row, signal?: AbortSignal) => {
    for (let left = 8; ; left--) {
      try {
        return await raw("/archive/" + op, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ ...target, ...body }),
          signal,
        });
      } catch (e) {
        // The server reads few archives at a time, and a cancelled preview can still hold a place.
        if (!left || signal?.aborted || !/readers busy/i.test((e as Error).message)) throw e;
        await new Promise((resolve) => setTimeout(resolve, 750));
        signal?.throwIfAborted();
      }
    }
  };
  const list = await (await post("list", {})).json();
  return {
    entries: list.entries.map((f: Row) => entry(f)),
    limit: 1000,
    async read(e, signal) {
      // A clipped image does not decode, so images come whole.
      const r = await post("download", { paths: [e.path], preview: !imageType(e.name) }, signal);
      return { blob: await r.blob(), truncated: r.headers.get("X-Preview-Truncated") === "true" };
    },
    async save(files, zip, progress, signal) {
      if (files.reduce((n, file) => n + file.size, 0) > 2 * 1024 ** 3)
        throw Error("Select up to 2 GiB at a time or download the original archive.");
      const r = await post("download", { paths: files.map((e) => e.path) }, signal);
      // Let the browser spool large blobs without retaining every chunk on the JS heap.
      let n = 0;
      const stream = r.body!.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
        transform(chunk, controller) {
          progress((n += chunk.byteLength));
          controller.enqueue(chunk);
        },
      }));
      const blob = await new Response(stream, { headers: { "Content-Type": "application/octet-stream" } }).blob();
      signal.throwIfAborted();
      const url = URL.createObjectURL(blob);
      click(url, files.length === 1 ? base(files[0]!.name) : zip);
      setTimeout(() => URL.revokeObjectURL(url), 60000);
    },
  };
}

/** Entry names from the manifest, for an archive that the server cannot read. */
export const listed = (version: Row): Source => ({
  entries: (version.entries || []).map((f: Row) => entry(f)),
  limit: 0,
  readonly: true,
  read: () => Promise.reject(Error("Not available")),
  save: () => Promise.reject(Error("Not available")),
});
