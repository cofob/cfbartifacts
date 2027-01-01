//! Read archive members without unpacking untrusted paths on the host.
use crate::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use tokio_util::io::{ReaderStream, SyncIoBridge};
use zip::{ZipWriter, write::SimpleFileOptions};

const PREVIEW: u64 = 1 << 20;
const MAX_OUTPUT: u64 = 2 << 30;
const MAX_SCAN: u64 = 32 << 30;
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub fn routes() -> Router<App> {
    Router::new().route("/archive/{action}", post(handle))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Query {
    artifact: String,
    version: String,
    archive: Option<String>,
    paths: Vec<String>,
    preview: bool,
}

struct Plan {
    bucket: Bucket,
    layers: Vec<Value>,
    manifest: BTreeMap<String, u64>,
    incremental: bool,
}

fn plan(db: &Store, h: &HeaderMap, q: &Query) -> Result<Plan> {
    // A transfer ticket grants only its pinned objects. A snapshot.snar
    // approval or an upload ticket cannot be used to open the archive.
    let grant = if auth::bearer(h).is_some_and(|t| t.contains('.')) {
        let (ticket, _) = transfer::ticket(db, h)?;
        ensure!(ticket["direction"] == "download", "Forbidden");
        Some(ticket)
    } else {
        ensure!(auth::identify(db, h, false)?.owner(), "Forbidden");
        None
    };
    let v = if let Some(t) = &grant {
        ensure!(q.artifact.is_empty() && q.version.is_empty(), "Use only the ticket's version");
        db.get(&version(s(t, "artifact"), s(t, "version")))?
    } else {
        db.resolve(&q.artifact, &q.version)?
    };
    let native = s(&v, "storage").starts_with("tar-");
    let incremental = v["storage"] == "tar-zst-incremental";
    let mut manifest = BTreeMap::new();
    let mut layers = Vec::new();
    if native {
        ensure!(q.archive.is_none(), "Omit archive for a snapshot");
        // Walk newest first. Copy only the object references, not older manifests.
        let mut current = &v;
        loop {
            ensure!(layers.len() < 256, "Invalid or excessively long snapshot chain");
            let file = arr(current, "files")
                .iter()
                .find(|f| s(f, "path").ends_with(".tar.zst"))
                .context("Missing archive layer")?;
            layers.push(file.clone());
            let parent = s(current, "parent");
            if parent.is_empty() {
                break;
            }
            current = db.docs.get(&version(s(&v, "artifact"), parent)).context("Missing parent version")?;
        }
        for item in arr(&v, "entries") {
            let path = s(item, "path");
            let size = item["size"].as_u64().context("Invalid snapshot size")?;
            ensure!(safe(path) && manifest.insert(path.to_owned(), size).is_none(), "Invalid snapshot paths");
        }
        ensure!(!incremental || !manifest.is_empty(), "Incremental browsing needs a file manifest");
    } else {
        let name = q.archive.as_deref().context("Specify the .tar.zst file")?;
        let lower = name.to_ascii_lowercase();
        ensure!(lower.ends_with(".tar.zst") || lower.ends_with(".tzst"), "Expected a tar.zst archive");
        layers = transfer::selection(db, &v, name)?;
    }
    if let Some(t) = grant {
        ensure!(layers.iter().all(|l| arr(&t, "files").iter().any(|f| f["key"] == l["key"])), "Forbidden");
    }
    Ok(Plan { bucket: db.bucket.clone(), layers, manifest, incremental })
}

async fn handle(State(app): State<App>, Path(action): Path<String>, h: HeaderMap, Json(q): Json<Query>) -> Response {
    async {
        if let Some(origin) = h.get(header::ORIGIN) {
            ensure!(origin == app.cfg.public_url.as_str(), "Forbidden");
        }
        let list = action == "list";
        ensure!(list || action == "download", "Not found");
        ensure!(list == q.paths.is_empty() && q.paths.len() <= 1000, "Select 1 to 1000 files for download");
        ensure!(!q.preview || q.paths.len() == 1, "Preview one file");
        let p = {
            let db = app.db.lock().await;
            plan(&db, &h, &q)?
        };
        if list && !p.manifest.is_empty() {
            return Ok(listing(p.manifest));
        }
        let slot = SLOTS.try_acquire().map_err(|_| anyhow::anyhow!("Archive readers busy. Retry shortly"))?;
        tokio::task::spawn_blocking(move || {
            let mut work = Scan::new(&q, &p.manifest, &app.cfg.data_dir)?;
            for layer in &p.layers {
                let b = &p.bucket;
                let obj = tokio::runtime::Handle::current()
                    .block_on(b.client.get_object().bucket(&b.name).key(b.key(s(layer, "key"))).send())
                    .context("Archive unavailable")?;
                let mut hash = Sha256::new();
                let input = SyncIoBridge::new(obj.body.into_async_read());
                let mut decoder = zstd::Decoder::new(Hashed(input, &mut hash)).context("Invalid Zstandard stream")?;
                decoder.window_log_max(26)?;
                work.scan(decoder, p.incremental)?;
                ensure!(format!("{:x}", hash.finalize()) == s(layer, "sha256"), "Archive checksum mismatch");
                if work.wanted.is_empty() {
                    break;
                }
            }
            work.finish(slot)
        })
        .await?
    }
    .await
    .unwrap_or_else(error)
}

struct Hashed<'a, R>(R, &'a mut Sha256);
impl<R: Read> Read for Hashed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}

fn listing(files: BTreeMap<String, u64>) -> Response {
    let entries: Vec<_> = files.into_iter().map(|(path, size)| json!({"path":path,"size":size})).collect();
    Json(json!({"entries":entries})).into_response()
}

enum Output {
    List(BTreeMap<String, u64>),
    Single(File),
    Batch(Box<ZipWriter<File>>),
}
struct Scan {
    // Source name at this layer -> requested name at the final snapshot.
    wanted: HashMap<String, (String, Option<u64>)>,
    output: Output,
    remaining: u64,
    scanned: u64,
    preview: bool,
    truncated: bool,
}

impl Scan {
    fn new(q: &Query, manifest: &BTreeMap<String, u64>, dir: &str) -> Result<Self> {
        let mut wanted = HashMap::new();
        for path in &q.paths {
            ensure!(safe(path) && path.len() <= 4096, "Unsafe file path");
            let size = manifest.get(path).copied();
            ensure!(manifest.is_empty() || size.is_some(), "Not found");
            ensure!(wanted.insert(path.clone(), (path.clone(), size)).is_none(), "Duplicate selection");
        }
        let output = match wanted.len() {
            0 => Output::List(BTreeMap::new()),
            1 => Output::Single(tempfile::tempfile_in(dir)?),
            _ => Output::Batch(Box::new(ZipWriter::new(tempfile::tempfile_in(dir)?))),
        };
        Ok(Self { wanted, output, remaining: MAX_OUTPUT, scanned: 0, preview: q.preview, truncated: false })
    }

    fn member(&mut self, path: String, size: u64, src: &mut impl Read) -> Result<()> {
        if let Output::List(files) = &mut self.output {
            files.insert(path, size);
            return Ok(());
        }
        let Some((name, expected)) = self.wanted.remove(&path) else { return Ok(()) };
        ensure!(expected.is_none_or(|n| n == size), "Snapshot size mismatch");
        let n = if self.preview { size.min(PREVIEW) } else { size };
        self.truncated = n < size;
        self.remaining =
            self.remaining.checked_sub(n).context("Selection exceeds 2 GiB. Download the original archive")?;
        let dest: &mut dyn Write = match &mut self.output {
            Output::Single(out) => out,
            Output::Batch(zip) => {
                zip.start_file(name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored))?;
                zip.as_mut()
            }
            Output::List(_) => unreachable!(),
        };
        ensure!(io::copy(&mut src.take(n), dest)? == n, "Truncated member");
        Ok(())
    }

    fn scan(&mut self, input: impl Read, incremental: bool) -> Result<()> {
        let mut limited = input.take(MAX_SCAN - self.scanned + 1);
        let mut seen = HashSet::new();
        let mut metadata = 16usize << 20;
        let mut renamed = Vec::new();
        let mut name = None;
        // Bound GNU long-name and PAX records before allocating their contents.
        let mut archive = tar::Archive::new(&mut limited);
        for (i, item) in archive.entries()?.raw(true).enumerate() {
            ensure!(i < 100_000, "Too many archive entries");
            let mut e = item.context("Invalid tar archive")?;
            let ty = e.header().entry_type();
            let size = e.size();
            if ty.is_gnu_longname() || ty.is_pax_local_extensions() || ty.as_byte() == b'D' && incremental {
                ensure!(size <= 8 << 20, "Oversized tar metadata");
                metadata = metadata.checked_sub(size as usize).context("Too much tar metadata")?;
                let mut data = Vec::new();
                e.read_to_end(&mut data)?;
                if ty.is_gnu_longname() {
                    name = Some(String::from_utf8(data)?.trim_end_matches('\0').to_string());
                } else if ty.is_pax_local_extensions() {
                    for field in tar::PaxExtensions::new(&data) {
                        let field = field?;
                        match field.key_bytes() {
                            b"path" => name = Some(field.value()?.to_string()),
                            b"size" => bail!("PAX size overrides are unsupported"),
                            k if k.starts_with(b"GNU.sparse.") => bail!("Sparse archives are unsupported"),
                            _ => {}
                        }
                    }
                } else {
                    name = None;
                    renames(&data, &mut renamed)?;
                }
                continue;
            }
            let raw = match name.take() {
                Some(n) => n,
                None => String::from_utf8(e.path_bytes().into_owned())?,
            };
            ensure!(!ty.is_gnu_sparse(), "Sparse archives are unsupported");
            if !ty.is_file() {
                continue;
            }
            let path = raw.trim_start_matches("./");
            ensure!(safe(path) && path.len() <= 4096, "Unsafe archive path");
            metadata = metadata.checked_sub(path.len()).context("Too many archive paths")?;
            ensure!(seen.insert(path.to_owned()), "Duplicate file in archive");
            self.member(path.to_owned(), size, &mut e)?;
        }
        // Validate the entire Zstandard frame and the S3 digest before serving any bytes.
        io::copy(&mut limited, &mut io::sink()).context("Invalid or truncated Zstandard stream")?;
        ensure!(limited.limit() > 0, "Archive scan exceeds 32 GiB");
        self.scanned = MAX_SCAN + 1 - limited.limit();
        for (from, to) in renamed.into_iter().rev() {
            let prefix = format!("{to}/");
            let old = std::mem::take(&mut self.wanted);
            for (p, value) in old {
                let key = if let Some(rest) = p.strip_prefix(&prefix) { format!("{from}/{rest}") } else { p };
                ensure!(key.len() <= 4096 && self.wanted.insert(key, value).is_none(), "Conflicting directory rename");
            }
        }
        Ok(())
    }

    fn finish(self, slot: tokio::sync::SemaphorePermit<'static>) -> Result<Response> {
        ensure!(self.wanted.is_empty(), "Not found");
        let (mut file, mime) = match self.output {
            Output::List(files) => return Ok(listing(files)),
            Output::Single(f) => (f, "application/octet-stream"),
            Output::Batch(z) => (z.finish()?, "application/zip"),
        };
        let len = file.metadata()?.len();
        file.rewind()?;
        // Keep the slot while a slow client still holds the temporary file open.
        use futures_util::StreamExt;
        let stream = ReaderStream::new(tokio::fs::File::from_std(file)).inspect(move |_| {
            let _ = &slot;
        });
        Ok(Response::builder()
            .header(header::CONTENT_TYPE, mime)
            .header(header::CONTENT_DISPOSITION, "attachment")
            .header(header::CONTENT_LENGTH, len)
            .header("x-preview-truncated", self.truncated.to_string())
            .body(Body::from_stream(stream))?)
    }
}

// GNU dumpdir records pair R (old directory) with T (new directory).
fn renames(data: &[u8], out: &mut Vec<(String, String)>) -> Result<()> {
    let mut records = data.split(|b| *b == 0);
    while let Some(record) = records.next() {
        if let Some(old) = record.strip_prefix(b"R") {
            let new = records.next().and_then(|v| v.strip_prefix(b"T")).context("Invalid rename")?;
            let old = std::str::from_utf8(old)?.trim_start_matches("./");
            let new = std::str::from_utf8(new)?.trim_start_matches("./");
            ensure!(safe(old) && safe(new) && out.len() < 1000, "Unsupported directory rename");
            out.push((old.to_string(), new.to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scan(entries: &[(&str, tar::EntryType)]) -> Result<Scan> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, kind) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_mode(0o644);
            h.set_size(0);
            h.set_entry_type(*kind);
            h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            builder.append(&h, io::empty())?;
        }
        let bytes = builder.into_inner()?;
        let mut job = Scan::new(&Query::default(), &BTreeMap::new(), ".")?;
        job.scan(bytes.as_slice(), false)?;
        Ok(job)
    }
    #[test]
    fn only_regular_files_are_listed() {
        use tar::EntryType::*;
        let job = scan(&[("./ok", Regular), ("dir/", Directory), ("pointer", Symlink), ("alias", Link)]).unwrap();
        let Output::List(list) = job.output else { panic!() };
        assert_eq!(list, BTreeMap::from([("ok".to_string(), 0)]));
    }
    #[test]
    fn unsafe_and_ambiguous_names_fail_closed() {
        use tar::EntryType::Regular;
        for path in ["../outside", "/absolute", "dir/../name", "C:/temp", "dir\\name"] {
            assert!(scan(&[(path, Regular)]).is_err());
        }
        assert!(scan(&[("a", Regular), ("./a", Regular)]).is_err());
    }
}
