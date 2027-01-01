use super::*;
use futures_util::{StreamExt, TryStreamExt, stream};
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path as FsPath;

fn digest(path: &FsPath) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
pub(super) fn info(path: &FsPath, name: &str) -> Result<Value> {
    let m = fs::metadata(path)?;
    Ok(
        json!({"path":name,"size":m.len(),"sha256":digest(path)?,"modified":chrono::DateTime::<chrono::Utc>::from(m.modified()?).to_rfc3339()}),
    )
}
pub(super) fn preview(u: &Upload) -> Result<Value> {
    let files = collect(&u.paths, &u.exclude)?;
    let total = files
        .iter()
        .map(|(p, _)| fs::metadata(p).map(|m| m.len()))
        .collect::<io::Result<Vec<_>>>()?
        .iter()
        .sum::<u64>();
    Ok(json!({"size":total,"files":files.into_iter().map(|(_,n)|n).collect::<Vec<_>>()}))
}
pub(super) fn collect(paths: &[PathBuf], exclude: &[String]) -> Result<Vec<(PathBuf, String)>> {
    let mut files = vec![];
    for root in paths {
        let single = paths.len() == 1 && root.is_dir();
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !exclude.iter().any(|n| e.file_name() == n.as_str()))
        {
            let entry = entry?;
            if entry.file_type().is_dir() {
                continue;
            }
            ensure!(entry.file_type().is_file(), "Unsupported file {}", entry.path().display());
            let src = entry.path();
            let relative = if single {
                src.strip_prefix(root)?
            } else {
                src.strip_prefix(root.parent().unwrap_or(FsPath::new("")))?
            };
            let name = relative.to_str().context("Non-UTF8 path")?.replace(std::path::MAIN_SEPARATOR, "/");
            ensure!(safe(&name), "Invalid path {name}");
            files.push((src.canonicalize()?, name))
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    ensure!(!files.is_empty(), "No files");
    Ok(files)
}
fn tar() -> Result<std::process::Command> {
    for name in ["gtar", "tar"] {
        if std::process::Command::new(name)
            .arg("--version")
            .output()
            .is_ok_and(|r| String::from_utf8_lossy(&r.stdout).contains("GNU tar"))
        {
            let mut cmd = std::process::Command::new(name);
            cmd.env_remove("TAR_OPTIONS");
            return Ok(cmd);
        }
    }
    bail!("Install GNU tar (macOS: brew install gnu-tar, Windows: MSYS2 tar or WSL)")
}
async fn package(c: &Client, t: &Value, u: &Upload, dir: &FsPath) -> Result<Vec<(PathBuf, String)>> {
    ensure!(u.paths.len() == 1 && u.paths[0].is_dir(), "Archive storage needs one directory");
    let snap = dir.join("snapshot.snar");
    let inc = t["storage"] == "tar-zst-incremental";
    if !inc && snap.exists() {
        fs::remove_file(&snap)?
    }
    if inc {
        let body = c
            .http
            .get(format!("{}/transfer/files/0", c.url))
            .bearer_auth(&c.token)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        fs::write(&snap, body)?
    }
    let name = if inc { "incremental.tar.zst" } else { "full.tar.zst" };
    let path = dir.join(name);
    let mut cmd = tar()?;
    cmd.arg("--create").arg("--listed-incremental").arg(&snap).arg("--file=-").arg("-C").arg(&u.paths[0]);
    for pattern in &u.exclude {
        cmd.arg(format!("--exclude={pattern}"));
    }
    let mut child = cmd.arg(".").stdout(std::process::Stdio::piped()).spawn()?;
    zstd::stream::copy_encode(child.stdout.take().unwrap(), fs::File::create(&path)?, 5)?;
    ensure!(child.wait()?.success(), "GNU tar failed. Check whether source files changed");
    Ok(vec![(path, name.into()), (snap, "snapshot.snar".into())])
}
fn progress(o: &Opt, total: u64) -> ProgressBar {
    if o.json || o.quiet || !io::stderr().is_terminal() {
        return ProgressBar::hidden();
    }
    let bar = ProgressBar::new(total);
    bar.set_style(
        ProgressStyle::with_template("{wide_bar} {percent}% {bytes}/{total_bytes} {bytes_per_sec} ETA {eta}").unwrap(),
    );
    bar
}
fn size(v: &Value) -> u64 {
    v["size"].as_u64().unwrap_or(0)
}
async fn request(c: &Client, t: &Value, i: usize, part: Option<u64>) -> Result<reqwest::RequestBuilder> {
    let method = if part.is_none() { reqwest::Method::GET } else { reqwest::Method::PUT };
    if yes(t, "direct") {
        let req = c.post("/transfer/sign", json!({"index":i,"part":part})).await?;
        let mut r = c.http.request(method, s(&req, "url"));
        if let Some(headers) = req["headers"].as_object() {
            for (k, v) in headers {
                r = r.header(k, v.as_str().unwrap_or_default())
            }
        }
        Ok(r)
    } else {
        let suffix = part.map(|x| format!("/{x}")).unwrap_or_default();
        Ok(c.http.request(method, format!("{}/transfer/files/{i}{suffix}", c.url)).bearer_auth(&c.token))
    }
}
async fn upload(o: &Opt, c: &Client, t: Value, paths: Vec<PathBuf>) -> Result<Value> {
    let files = arr(&t, "files");
    ensure!(files.len() == paths.len(), "Local file list changed");
    let bar = progress(o, files.iter().map(size).sum());
    let mut jobs = vec![];
    for (i, (f, path)) in files.iter().zip(&paths).enumerate() {
        if yes(f, "done") {
            bar.inc(size(f));
            continue;
        }
        ensure!(digest(path)? == s(f, "sha256"), "File changed: {}", path.display());
        let part = f["part_size"].as_u64().context("Missing part size")?;
        for n in 1..=size(f).div_ceil(part) {
            let offset = (n - 1) * part;
            let len = part.min(size(f) - offset);
            if f["parts"][n.to_string()].is_string() {
                bar.inc(len);
                continue;
            }
            jobs.push((i, n, path, offset, len))
        }
    }
    let bar_ref = &bar;
    let transfer = &t;
    stream::iter(jobs)
        .map(|(i, n, path, offset, len)| async move {
            for attempt in 0..4 {
                let mut file = fs::File::open(path)?;
                file.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0; len as usize];
                file.read_exact(&mut buf)?;
                let res = request(c, transfer, i, Some(n))
                    .await?
                    .body(buf)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status);
                match res {
                    Ok(_) => {
                        bar_ref.inc(len);
                        break;
                    }
                    Err(e) if attempt == 3 => return Err(e.without_url().into()),
                    Err(_) => tokio::time::sleep(Duration::from_secs(1 << attempt)).await,
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .buffer_unordered(3)
        .try_collect::<Vec<_>>()
        .await?;
    bar.finish();
    c.post("/transfer/finish", json!({})).await
}
fn destination(root: &FsPath, name: &str) -> Result<PathBuf> {
    ensure!(safe(name), "Unsafe file name");
    let mut dest = root.to_owned();
    for component in name.split('/') {
        dest.push(component);
        if let Ok(meta) = dest.symlink_metadata() {
            ensure!(!meta.file_type().is_symlink(), "Refusing symlink {}", dest.display())
        }
    }
    fs::create_dir_all(dest.parent().unwrap())?;
    Ok(dest)
}
fn extract(layers: &[PathBuf], target: &FsPath) -> Result<()> {
    fs::create_dir_all(target)?;
    ensure!(!target.is_symlink() && fs::read_dir(target)?.next().is_none(), "Restore needs an empty directory");
    for path in layers {
        let mut reader = tar::Archive::new(zstd::Decoder::new(fs::File::open(path)?)?);
        for entry in reader.entries()? {
            let e = entry?;
            ensure!(
                e.path()?
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)),
                "Unsafe archive path"
            );
            let typ = e.header().entry_type();
            ensure!(typ.is_file() || typ.is_dir() || typ.as_byte() == b'D', "Unsupported entry in snapshot");
        }
        let mut child = tar()?
            .args(["--extract", "--incremental", "--no-same-owner", "--no-same-permissions", "--file=-", "-C"])
            .arg(target)
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        zstd::stream::copy_decode(fs::File::open(path)?, child.stdin.take().unwrap())?;
        ensure!(child.wait()?.success(), "Restore failed")
    }
    Ok(())
}
async fn download(o: &Opt, c: &Client, t: &Value, out: &FsPath, restore: bool, work: &FsPath) -> Result<Value> {
    let files = arr(t, "files");
    let bar = progress(o, files.iter().map(size).sum());
    let archive = restore && s(t, "storage").starts_with("tar-");
    let dir = if archive { work } else { out };
    let mut layers = vec![];
    for (i, f) in files.iter().enumerate() {
        let name = s(f, "path");
        let dest = destination(dir, name)?;
        if name.ends_with(".tar.zst") {
            layers.push(dest.clone())
        }
        if dest.exists() {
            if digest(&dest)? == s(f, "sha256") {
                bar.inc(size(f));
                continue;
            }
            o.confirm(&format!("Replace {}?", dest.display()))?;
        }
        let part = destination(dir, &format!("{name}.{}.part", s(t, "id")))?;
        let mut written = fs::metadata(&part).map(|m| m.len()).unwrap_or_default();
        ensure!(written <= size(f), "Invalid partial file");
        bar.inc(written);
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&part)?;
        for attempt in 0..4 {
            if written == size(f) {
                break;
            }
            let mut req = request(c, t, i, None).await?;
            if written > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={written}-"))
            }
            let mut res = match req.send().await.and_then(reqwest::Response::error_for_status) {
                Ok(v) => v,
                Err(e) if attempt == 3 => return Err(e.without_url().into()),
                Err(_) => continue,
            };
            if written > 0 {
                ensure!(res.status() == 206, "Server ignored Range")
            }
            while let Ok(Some(chunk)) = res.chunk().await {
                file.write_all(&chunk)?;
                written += chunk.len() as u64;
                bar.inc(chunk.len() as u64)
            }
        }
        drop(file);
        ensure!(written == size(f), "Transfer interrupted");
        if digest(&part)? != s(f, "sha256") {
            fs::remove_file(&part)?;
            bail!("SHA-256 mismatch for {name}")
        }
        fs::rename(&part, &dest)?;
    }
    bar.finish();
    if archive {
        ensure!(!layers.is_empty(), "Missing archive");
        extract(&layers, out)?
    }
    Ok(json!({"version":t["version"],"files":files.len(),"output":out,"verified":true}))
}
async fn status(c: &Client) -> Result<Value> {
    c.post("/transfer/status", json!({})).await
}
pub(super) async fn execute(o: &Opt, c: &Client, ticket: bool) -> Result<Value> {
    if let Cmd::Encrypt(e) = &o.cmd {
        return e.upload(o, c).await;
    }
    if !ticket && o.interactive() && !o.yes && matches!(o.cmd, Cmd::Upload(_) | Cmd::Restore(_) | Cmd::Download(_)) {
        let (direction, artifact) = match &o.cmd {
            Cmd::Upload(u) => ("upload", u.to.as_deref()),
            Cmd::Download(d) | Cmd::Restore(d) => ("download", d.artifact.as_deref()),
            _ => unreachable!(),
        };
        if let Some(name) = artifact {
            let target = c.target(name).split('@').next().unwrap().to_string();
            let transfers = c.api("transfers", json!({})).await?;
            for t in transfers.as_array().into_iter().flatten().filter(|t| {
                t["direction"] == direction
                    && t["artifact"] == target
                    && matches!(s(t, "status"), "uploading" | "ready")
            }) {
                let id = s(t, "id");
                if slug(id)
                    && home()?.join("transfers").join(id).join("state.json").exists()
                    && prompt(&format!("Resume {target} ({id})?"), "y")?.eq_ignore_ascii_case("y")
                {
                    let state: Value =
                        serde_json::from_slice(&fs::read(home()?.join("transfers").join(id).join("state.json"))?)?;
                    ensure!(state["server"] == c.url, "Profile mismatch");
                    let tx = c.api("resume", json!({"id":id})).await?;
                    return perform(
                        o,
                        &c.ticket(&tx),
                        None,
                        state["output"].as_str().map(PathBuf::from),
                        yes(&state, "restore"),
                        Some(state),
                        false,
                    )
                    .await;
                }
            }
        }
    }
    let mut source = None;
    let mut out = None;
    let mut restore = false;
    let mut saved = None;
    let tx = match &o.cmd {
        Cmd::Upload(u) => {
            let files = collect(&u.paths, &u.exclude)?;
            let total = files
                .iter()
                .map(|(path, _)| fs::metadata(path).map(|m| m.len()))
                .collect::<io::Result<Vec<_>>>()?
                .iter()
                .sum::<u64>();

            if !o.quiet && !o.json {
                eprintln!("{} files · {}", files.len(), indicatif::HumanBytes(total))
            }
            source = Some((u, files));
            if ticket {
                None
            } else {
                let mut v = u.meta.value()?;
                let fallback =
                    u.paths[0].canonicalize()?.file_name().context("Provide --to")?.to_string_lossy().replace(' ', "-");
                let dest = match &u.to {
                    Some(dest) => c.target(dest),
                    None => {
                        let project = if o.interactive() { prompt("Project", &c.project)? } else { c.project.clone() };
                        format!("{project}/{fallback}")
                    }
                };
                let (p, name) = dest.split_once('/').context("Specify --to project/name")?;
                ensure!(slug(p) && slug(name), "Specify --to project/name");
                v["project"] = json!(p);
                v["name"] = json!(name);
                v["direct"] = json!(u.direct);
                v["storage"] = json!(u.storage.as_deref().unwrap_or("files"));
                if o.interactive() && !o.yes {
                    for (key, label, default) in [
                        ("title", "Title", name),
                        ("description", "Description", ""),
                        ("storage", "Storage (files, files-dedup, tar-zst, tar-zst-incremental)", "files"),
                    ] {
                        if v[key].is_null() || key == "storage" && u.storage.is_none() {
                            v[key] = json!(prompt(label, default)?)
                        }
                    }
                    if v["tags"].is_null() {
                        v["tags"] = json!(
                            prompt("Tags (comma separated)", "")?
                                .split(',')
                                .map(str::trim)
                                .filter(|x| !x.is_empty())
                                .collect::<Vec<_>>()
                        )
                    }
                    o.confirm(&format!("Upload to {dest}?"))?
                }
                if v["title"].is_null() {
                    v["title"] = json!(name)
                }
                Some(c.api("prepare_upload", v).await?)
            }
        }
        Cmd::Download(d) | Cmd::Restore(d) => {
            restore = matches!(o.cmd, Cmd::Restore(_));
            ensure!(!restore || d.file.is_none(), "Use download for one file");
            out = d.output.clone();
            if ticket {
                None
            } else {
                let target = c.target(d.artifact.as_deref().context("Specify an artifact")?);
                Some(
                    c.api(
                        "prepare_download",
                        json!({"artifact":target,"version":d.version,"path":d.file,"direct":d.direct}),
                    )
                    .await?,
                )
            }
        }
        Cmd::Verify { artifact: name } => Some(c.api("prepare_download", json!({"artifact":c.target(name)})).await?),
        Cmd::Resume { id } => {
            ensure!(slug(id), "Invalid ID");
            let state: Value = serde_json::from_slice(
                &fs::read(home()?.join("transfers").join(id).join("state.json"))
                    .context("Missing local transfer state")?,
            )?;
            ensure!(state["server"] == c.url, "Profile mismatch");
            restore = yes(&state, "restore");
            out = state["output"].as_str().map(PathBuf::from);
            saved = Some(state);
            Some(c.api("resume", json!({"id":id})).await?)
        }
        _ => bail!("Unsupported command"),
    };
    let scoped;
    let c = if let Some(tx) = tx {
        scoped = c.ticket(&tx);
        &scoped
    } else {
        c
    };
    perform(o, c, source, out, restore, saved, ticket).await
}
type LocalFiles<'a> = (&'a Upload, Vec<(PathBuf, String)>);
pub(super) async fn perform(
    o: &Opt,
    c: &Client,
    source: Option<LocalFiles<'_>>,
    out: Option<PathBuf>,
    restore: bool,
    saved: Option<Value>,
    ticket: bool,
) -> Result<Value> {
    let mut t = status(c).await?;
    let id = s(&t, "id").to_owned();
    ensure!(slug(&id), "Invalid transfer");
    let dir = home()?.join("transfers").join(&id);
    fs::create_dir_all(&dir)?;
    let state_path = dir.join("state.json");
    if !o.quiet && !o.json {
        eprintln!("Transfer {id} · {}", s(&t, "artifact"))
    }
    let operation = async {
        let result = if t["direction"] == "upload" {
            ensure!(source.is_some() || saved.is_some(), "Expected download ticket");
            if t["status"] == "complete" {
                return Ok(t);
            }
            let paths = if let Some((u, files)) = source {
                let archive = s(&t, "storage").starts_with("tar-");
                if archive {
                    ensure!(
                        !dir.canonicalize()?.starts_with(u.paths[0].canonicalize()?),
                        "Choose CFBARTIFACTS_HOME outside the archive source"
                    );
                }
                let entries: Vec<_> = if archive {
                    files
                        .iter()
                        .map(|(src, name)| json!({"path":name,"size":fs::metadata(src).ok().map(|m|m.len())}))
                        .collect()
                } else {
                    vec![]
                };
                let files = if archive && t["status"] == "pending" {
                    package(c, &t, u, &dir).await?
                } else if archive {
                    arr(&t, "files").iter().map(|f| (dir.join(s(f, "path")), s(f, "path").to_owned())).collect()
                } else {
                    files
                };
                let manifest = files.iter().map(|(p, n)| info(p, n)).collect::<Result<Vec<_>>>()?;
                let paths = files.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
                write_private(
                    &state_path,
                    &serde_json::to_vec(&json!({"paths":paths,"server":c.url,"files":manifest,"entries":entries}))?,
                )?;
                if t["status"] == "pending" {
                    t = c.post("/transfer/manifest", json!({"files":manifest,"entries":entries})).await?
                }
                paths
            } else {
                let state = saved.context("Missing transfer state")?;
                if t["status"] == "pending" {
                    t = c
                        .post(
                            "/transfer/manifest",
                            json!({"files":state["files"],"entries":state["entries"],"encryption":state["encryption"]}),
                        )
                        .await?
                }
                serde_json::from_value(state["paths"].clone())?
            };
            if !o.json && !o.quiet {
                let reused: u64 = arr(&t, "files").iter().filter(|f| yes(f, "reused")).map(size).sum();
                eprintln!("{} · reused {} · base {}", s(&t, "storage"), indicatif::HumanBytes(reused), s(&t, "parent"))
            }
            upload(o, c, t, paths).await?
        } else {
            ensure!(source.is_none() && !matches!(o.cmd, Cmd::Encrypt(_)), "Expected upload ticket");
            let verify = matches!(o.cmd, Cmd::Verify { .. });
            let dir_name = s(&t, "artifact").split('/').next_back().filter(|n| slug(n)).unwrap_or("download");
            let dest = if verify {
                dir.join("verify")
            } else {
                std::env::current_dir()?.join(out.unwrap_or_else(|| PathBuf::from(dir_name)))
            };
            write_private(&state_path, &serde_json::to_vec(&json!({"server":c.url,"output":dest,"restore":restore}))?)?;
            download(o, c, &t, &dest, restore, &dir.join("layers")).await?
        };
        Ok::<_, anyhow::Error>(result)
    };
    let hint =
        if ticket { "Run the same ticket command again".to_owned() } else { format!("Run cfbartifacts resume {id}") };
    let result = tokio::select! {
        result=operation=>result.with_context(||format!("Transfer {id} stopped. {hint}"))?,
        _=tokio::signal::ctrl_c()=>bail!("Transfer paused. {hint}")
    };
    let _ = fs::remove_dir_all(&dir);
    Ok(result)
}
