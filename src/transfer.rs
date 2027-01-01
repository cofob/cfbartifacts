use crate::*;
use aws_sdk_s3::{
    presigning::PresigningConfig,
    types::{CompletedMultipartUpload, CompletedPart},
};
use std::collections::BTreeMap;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/transfer/{op}", post(control))
        .route("/file/{project}/{name}/{version}/{index}", get(web_file))
        .route("/transfer/files/{i}", get(download))
        .route("/transfer/files/{i}/{n}", axum::routing::put(upload))
        .route("/public/{token}", get(public))
        .route("/public/{token}/{i}", get(public_file))
}
fn check_time(t: &Value) -> Result<()> {
    ensure!(t["expires"].as_i64().unwrap_or_default() > now(), "Expired transfer");
    ensure!(t["status"] != "cancelled", "Cancelled transfer");
    Ok(())
}
pub(crate) fn ticket(db: &Store, h: &HeaderMap) -> Result<(Value, Actor)> {
    let token = auth::bearer(h).context("Unauthorized")?;
    let (id, secret) = token.split_once('.').context("Unauthorized")?;
    ensure!(slug(id), "Unauthorized");
    let t = db.get(&internal("uploads", id))?;
    ensure!(t["ticket_hash"] == secret::hash(secret), "Unauthorized");
    check_time(&t)?;
    let a = auth::actor_for(db, s(&t, "actor"))?;
    let p = s(&t, "project");
    if t["direction"] == "upload" {
        a.require(p, "upload")?;
        ensure!(!yes(&t, "append") || a.can(p, "catalog"), "Forbidden");
        if t["storage"] == "files-dedup" {
            a.require(p, "catalog")?
        }
    } else if !a.can(p, "download") {
        ensure!(a.ask(p), "Forbidden");
        let approval = db.get(&internal("approvals", s(&t, "approval")))?;
        ensure!(approval["transfer"] == id && approval["status"] == "approved", "Forbidden");
    }
    Ok((t, a))
}
pub fn visible(t: &Value) -> Value {
    let mut v = t.clone();
    sanitize(&mut v, false);
    for name in ["meta", "entries"] {
        v.as_object_mut().unwrap().remove(name);
    }
    v
}
pub async fn issue(db: &mut Store, c: &Config, a: &Actor, mut t: Value) -> Result<Value> {
    let id = s(&t, "id").to_string();
    let secret = secret::random();
    t["ticket_hash"] = json!(secret::hash(&secret));
    t["direct"] = json!(a.can(s(&t, "project"), "direct_transfer") && yes(&t, "direct"));
    if t["direction"] == "download" {
        ensure!(
            a.can(s(&t, "project"), "download") || a.ask(s(&t, "project")) && t["approval"].is_string(),
            "Forbidden"
        );
    }
    db.save(internal("uploads", &id), t.clone()).await?;
    let mut out = visible(&t);
    out["ticket"] = json!(format!("{id}.{secret}"));
    out["server"] = json!(c.public_url);
    out["command"] = json!(format!(
        "cfbartifacts {} --server {} --ticket-stdin{}",
        s(&t, "direction"),
        c.public_url,
        if t["direction"] == "upload" { " PATH" } else { "" }
    ));
    out["install"] = mcp::install(c);
    Ok(out)
}
pub fn meta(v: &Value) -> Value {
    let mut m = json!({});
    for k in [
        "title",
        "summary",
        "description",
        "contents",
        "tags",
        "repository",
        "branch",
        "commit",
        "links",
        "encryption",
        "custom",
        "model",
        "harness",
        "session",
        "task",
        "created_at",
    ] {
        if !v[k].is_null() {
            m[k] = v[k].clone()
        }
    }
    m
}
fn upload_record(db: &Store, a: &Actor, v: &Value, mode: &str) -> Result<Value> {
    let p = s(v, "project");
    a.require(p, "upload")?;
    ensure!(slug(p) && db.docs.contains_key(&project(p)), "Not found");
    let id = uid();
    let name = if a.can(p, "catalog") && !s(v, "name").is_empty() { s(v, "name") } else { &id[..12] };
    ensure!(slug(name), "Invalid artifact name");
    let target = format!("{p}/{name}");
    let append = db.docs.contains_key(&artifact(&target));
    ensure!(a.can(p, "catalog") || (!append && matches!(mode, "files" | "tar-zst" | "fileless")), "Forbidden");
    Ok(json!({
        "id":id, "project":p, "artifact":target, "append":append, "storage":mode, "meta":meta(v),
        "submitted":timestamp(), "actor":a.id, "connector":a.name, "source":a.kind
    }))
}
pub async fn fileless(db: &mut Store, a: &Actor, v: &Value) -> Result<Value> {
    let mut record = upload_record(db, a, v, "fileless")?;
    let location = s(v, "storage").trim();
    ensure!(
        !location.is_empty() && location.len() <= 8192,
        "Describe the external storage location (up to 8192 bytes)"
    );
    ensure!(!s(v, "title").trim().is_empty(), "Supply a title");
    record["meta"]["storage"] = json!(location);
    record["started"] = record["submitted"].clone();
    record["entries"] = json!([]);
    record["version"] = json!(format!("{}-{}", chrono::Utc::now().format("%Y-%m-%dT%H%M%SZ"), s(&record, "id")));
    commit_version(db, &record, vec![]).await?;
    db.get(&version(s(&record, "artifact"), s(&record, "version")))
}
pub async fn prepare(db: &mut Store, c: &Config, a: &Actor, v: &Value) -> Result<Value> {
    let mode = match s(v, "storage") {
        "" => "files",
        x => x,
    };
    ensure!(matches!(mode, "files" | "files-dedup" | "tar-zst" | "tar-zst-incremental"), "Unknown storage mode");
    let p = s(v, "project");
    let mut t = upload_record(db, a, v, mode)?;
    let target = s(&t, "artifact").to_owned();
    t["direction"] = json!("upload");
    t["status"] = json!("pending");
    t["expires"] = json!(now() + 86400);
    t["direct"] = json!(yes(v, "direct"));
    if mode == "tar-zst-incremental" {
        let last = db.resolve(&target, "latest")?;
        ensure!(s(&last, "storage").starts_with("tar-"), "Start with a full tar-zst version");
        t["parent"] = last["id"].clone();
        if a.ask(p) {
            let rid = s(v, "snapshot_approval");
            let k = internal("approvals", rid);
            let mut req = db.get(&k).context("Request a download of snapshot.snar and pass snapshot_approval")?;
            ensure!(
                req["actor"] == a.id
                    && req["artifact"] == target
                    && req["version"] == last["id"]
                    && req["path"] == "snapshot.snar"
                    && req["status"] == "approved"
                    && req["transfer"].is_null()
                    && req["expires"].as_i64().unwrap_or_default() > now(),
                "Forbidden"
            );
            req["transfer"] = t["id"].clone();
            db.save(k, req).await?;
            t["snapshot_approval"] = json!(rid);
        } else {
            a.require(p, "download")?
        }
    }
    issue(db, c, a, t).await
}
fn checked_file(f: &Value) -> Result<Value> {
    let name = s(f, "path");
    let hash = s(f, "sha256");
    ensure!(safe(name) && hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()), "Invalid path or SHA-256");
    let size = f["size"].as_u64().context("Missing size")?;
    ensure!(size <= 5 * 1024u64.pow(4), "Object too large");
    let part = (32u64 << 20).max(size.div_ceil(10000).next_multiple_of(1048576));
    Ok(
        json!({"path":name,"size":size,"part_size":part,"sha256":hash,"modified":f["modified"],"mime":mime_guess::from_path(name).first_or_octet_stream().to_string()}),
    )
}
async fn start(b: &Bucket, f: &mut Value) -> Result<()> {
    let path = s(f, "key");
    if f["size"] == 0 {
        b.put(path, Vec::<u8>::new(), "application/octet-stream").await?;
        f["done"] = json!(true);
    } else {
        let res = b
            .client
            .create_multipart_upload()
            .bucket(&b.name)
            .key(b.key(path))
            .content_type("application/octet-stream")
            .send()
            .await?;
        f["upload_id"] = json!(res.upload_id().context("No upload ID")?);
    }
    Ok(())
}
async fn manifest(db: &mut Store, t: &mut Value, v: &Value) -> Result<()> {
    ensure!(t["status"] == "pending", "Manifest already set");
    let files = arr(v, "files");
    ensure!(!files.is_empty(), "No files");
    let a = s(t, "artifact").to_owned();
    let tag = format!("{}-{}", chrono::Utc::now().format("%Y-%m-%dT%H%M%SZ"), s(t, "id"));
    let root = version(&a, &tag).trim_end_matches("version.json").to_owned();
    let archive = s(t, "storage").starts_with("tar-");
    if archive {
        let name = if t["storage"] == "tar-zst" { "full.tar.zst" } else { "incremental.tar.zst" };
        ensure!(
            files.len() == 2 && files[0]["path"] == name && files[1]["path"] == "snapshot.snar",
            "Expected archive and snapshot.snar"
        );
    }
    let mut paths = std::collections::HashSet::new();
    let mut dirs = std::collections::HashSet::new();
    let mut out = vec![];
    let prev = db.versions(&a);
    for input in files {
        let mut f = checked_file(input)?;
        let path = s(input, "path");
        ensure!(paths.insert(path), "Duplicate path");
        ensure!(!dirs.contains(path), "A file would shadow a directory");
        for (pos, _) in path.match_indices('/') {
            ensure!(!paths.contains(&path[..pos]), "A file would shadow a directory");
            dirs.insert(&path[..pos]);
        }
        f["key"] = json!(format!("{root}{}{path}", if archive { "" } else { "files/" }));
        ensure!(db.bucket.key(s(&f, "key")).len() <= 1024, "S3 key too long");
        if t["storage"] == "files-dedup"
            && let Some(old) = prev
                .iter()
                .filter(|r| s(r, "storage").starts_with("files"))
                .flat_map(|r| arr(r, "files"))
                .find(|old| old["sha256"] == f["sha256"] && old["size"] == f["size"])
        {
            ensure!(db.bucket.digest(s(old, "key")).await? == s(&f, "sha256"), "Cannot verify previous file");
            f["key"] = old["key"].clone();
            f["reused"] = json!(true);
            f["done"] = json!(true);
        }
        out.push(f)
    }
    t["version"] = json!(tag);
    t["started"] = json!(timestamp());
    if v["encryption"].is_object() {
        t["meta"]["encryption"] = v["encryption"].clone();
    }
    t["entries"] = v["entries"].clone();
    t["files"] = json!(out);
    t["status"] = json!("uploading");
    db.save(internal("uploads", s(t, "id")), t.clone()).await?;
    Ok(())
}
fn part_len(f: &Value, n: i32) -> Result<u64> {
    let len = f["size"].as_u64().context("Missing size")?;
    let part = f["part_size"].as_u64().context("Missing part size")?;
    ensure!((1..=10000).contains(&n) && ((n - 1) as u64) * part < len, "Invalid part");
    Ok(part.min(len - (n - 1) as u64 * part))
}
async fn parts(b: &Bucket, f: &Value) -> Result<Option<BTreeMap<i32, String>>> {
    let mut list = BTreeMap::new();
    let mut pages = b
        .client
        .list_parts()
        .bucket(&b.name)
        .key(b.key(s(f, "key")))
        .upload_id(s(f, "upload_id"))
        .into_paginator()
        .send();
    while let Some(page) = pages.next().await {
        use aws_sdk_s3::error::ProvideErrorMetadata;
        let page = match page {
            Ok(page) => page,
            Err(e) if e.as_service_error().and_then(|e| e.code()) == Some("NoSuchUpload") => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        for p in page.parts() {
            let n = p.part_number().context("Missing part")?;
            if p.size() == Some(part_len(f, n)? as i64) {
                list.insert(n, p.e_tag().context("Missing ETag")?.to_owned());
            }
        }
    }
    Ok(Some(list))
}
async fn reconcile(db: &mut Store, t: &mut Value) -> Result<()> {
    let b = &db.bucket;
    for f in t["files"].as_array_mut().context("Set manifest first")? {
        if yes(f, "done") {
            continue;
        }
        if !s(f, "upload_id").is_empty() {
            match parts(b, f).await {
                Ok(Some(list)) => {
                    f["parts"] = json!(list);
                    continue;
                }
                Ok(None) => {
                    if let Ok(obj) = b.client.head_object().bucket(&b.name).key(b.key(s(f, "key"))).send().await {
                        ensure!(obj.content_length() == f["size"].as_i64(), "Object size mismatch");
                        f["done"] = json!(true);
                        continue;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        start(b, f).await?;
        f["parts"] = json!({});
    }
    db.save(internal("uploads", s(t, "id")), t.clone()).await
}
pub async fn finish(db: &mut Store, t: &mut Value) -> Result<Value> {
    if t["status"] == "complete" {
        return Ok(visible(t));
    }
    ensure!(t["status"] == "uploading", "Set manifest first");
    reconcile(db, t).await?;
    let a = s(t, "artifact").to_owned();
    if !s(t, "parent").is_empty() {
        ensure!(db.resolve(&a, "latest")?["id"] == t["parent"], "Base version changed")
    }
    let tag = s(t, "version").to_owned();
    if !db.docs.contains_key(&version(&a, &tag)) {
        ensure!(
            yes(t, "append")
                || !db.docs.contains_key(&artifact(&a))
                || db.docs[&artifact(&a)]["first_upload"] == t["id"],
            "Artifact created concurrently"
        );
        let b = &db.bucket;
        let mut files = vec![];
        for f in arr(t, "files") {
            if !yes(f, "done") {
                let parts: BTreeMap<i32, String> = serde_json::from_value(f["parts"].clone())?;
                let count = f["size"].as_u64().unwrap().div_ceil(f["part_size"].as_u64().unwrap());
                ensure!(parts.len() == count as usize, "Missing parts");
                let completed = parts
                    .into_iter()
                    .map(|(n, etag)| CompletedPart::builder().part_number(n).e_tag(etag).build())
                    .collect();
                b.client
                    .complete_multipart_upload()
                    .bucket(&b.name)
                    .key(b.key(s(f, "key")))
                    .upload_id(s(f, "upload_id"))
                    .multipart_upload(CompletedMultipartUpload::builder().set_parts(Some(completed)).build())
                    .send()
                    .await?;
            }
            if yes(t, "direct") {
                let head = b.client.head_object().bucket(&b.name).key(b.key(s(f, "key"))).send().await?;
                ensure!(head.content_length() == f["size"].as_i64(), "Object size mismatch");
            }
            let mut file = f.clone();
            for name in ["upload_id", "parts", "done", "part_size"] {
                file.as_object_mut().unwrap().remove(name);
            }
            if !yes(t, "direct") {
                ensure!(b.digest(s(f, "key")).await? == s(f, "sha256"), "SHA-256 mismatch");
                file["verified"] = json!(true)
            } else {
                file["verified"] = json!(false)
            }
            files.push(file)
        }
        commit_version(db, t, files).await?;
    }
    t["status"] = json!("complete");
    db.save(internal("uploads", s(t, "id")), t.clone()).await?;
    Ok(visible(t))
}
async fn commit_version(db: &mut Store, t: &Value, files: Vec<Value>) -> Result<()> {
    let a = s(t, "artifact");
    let tag = s(t, "version");
    let index = db.versions(a).len() + 1;
    let restore = match s(t, "storage") {
        "fileless" => "See meta.storage for the external location",
        "tar-zst-incremental" => {
            "Apply full then incremental archives in order with GNU tar --listed-incremental=/dev/null"
        }
        _ => "Download files or extract full.tar.zst",
    };
    let v = json!({
        "key_prefix":db.bucket.prefix, "kind":"version", "id":tag, "number":index, "project":t["project"],
        "artifact":a, "storage":t["storage"], "parent":t["parent"], "meta":t["meta"], "submitted":t["submitted"],
        "started":t["started"], "completed":timestamp(), "actor":t["actor"], "source":t["source"],
        "connector":t["connector"], "files":files, "entries":t["entries"], "restore":restore
    });
    if !db.docs.contains_key(&artifact(a)) {
        // Locations are version-specific. The artifact view resolves the latest one.
        let mut metadata = t["meta"].clone();
        if let Some(fields) = metadata.as_object_mut() {
            fields.remove("storage");
        }
        db.save(artifact(a),json!({"kind":"artifact","first_upload":t["id"],"project":t["project"],"id":a,"meta":metadata,"created":timestamp(),"archived":false})).await?
    }
    db.save(version(a, tag), v).await?;
    db.event(s(t, "actor"), "uploaded", a).await
}
pub async fn abort(db: &mut Store, t: &mut Value) -> Result<Value> {
    ensure!(t["direction"] == "upload", "Forbidden");
    ensure!(t["status"] != "complete", "Already complete");
    for f in arr(t, "files") {
        if !s(f, "upload_id").is_empty() {
            let b = &db.bucket;
            let _ = b
                .client
                .abort_multipart_upload()
                .bucket(&b.name)
                .key(b.key(s(f, "key")))
                .upload_id(s(f, "upload_id"))
                .send()
                .await;
        }
    }
    t["status"] = json!("cancelled");
    db.save(internal("uploads", s(t, "id")), t.clone()).await?;
    Ok(visible(t))
}
async fn control(State(app): State<App>, Path(op): Path<String>, h: HeaderMap, Json(v): Json<Value>) -> Response {
    response(control_inner(app, op, h, v).await)
}
async fn control_inner(app: App, op: String, h: HeaderMap, v: Value) -> Result<Value> {
    let mut db = app.db.lock().await;
    let (mut t, a) = ticket(&db, &h)?;
    if op == "status" {
        if t["status"] == "uploading" {
            reconcile(&mut db, &mut t).await?
        }
        return Ok(visible(&t));
    }
    if op == "sign" {
        ensure!(yes(&t, "direct") && a.can(s(&t, "project"), "direct_transfer"), "Forbidden");
        let i = v["index"].as_u64().context("Missing index")? as usize;
        let f = arr(&t, "files").get(i).context("Not found")?;
        let b = &db.bucket;
        let cfg = PresigningConfig::expires_in(Duration::from_secs(300))?;
        let req = if t["direction"] == "download" {
            b.client.get_object().bucket(&b.name).key(b.key(s(f, "key"))).presigned(cfg).await?
        } else {
            let n = i32::try_from(v["part"].as_i64().context("Missing part")?)?;
            ensure!(t["status"] == "uploading" && !yes(f, "done"), "Forbidden");
            b.client
                .upload_part()
                .bucket(&b.name)
                .key(b.key(s(f, "key")))
                .upload_id(s(f, "upload_id"))
                .part_number(n)
                .content_length(part_len(f, n)? as i64)
                .presigned(cfg)
                .await?
        };
        return Ok(
            json!({"url":req.uri(),"headers":req.headers().filter(|(k,_)|*k!="host").collect::<HashMap<_,_>>() }),
        );
    }
    ensure!(t["direction"] == "upload", "Forbidden");
    match op.as_str() {
        "manifest" => {
            manifest(&mut db, &mut t, &v).await?;
            reconcile(&mut db, &mut t).await?;
            Ok(visible(&t))
        }
        "finish" => finish(&mut db, &mut t).await,
        "cancel" => abort(&mut db, &mut t).await,
        _ => bail!("Not found"),
    }
}
async fn upload(State(app): State<App>, Path((i, n)): Path<(usize, i32)>, h: HeaderMap, body: Body) -> Response {
    response(
        async {
            let db = app.db.lock().await;
            let (t, _) = ticket(&db, &h)?;
            ensure!(t["direction"] == "upload" && t["status"] == "uploading", "Forbidden");
            let f = arr(&t, "files").get(i).context("Not found")?;
            ensure!(!yes(f, "done"), "Already uploaded");
            let size = part_len(f, n)?;
            ensure!(
                h.get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()) == Some(size),
                "Wrong part size"
            );
            let b = db.bucket.clone();
            drop(db);
            let req = b
                .client
                .upload_part()
                .bucket(&b.name)
                .key(b.key(s(f, "key")))
                .upload_id(s(f, "upload_id"))
                .part_number(n)
                .content_length(size as i64)
                .presigned(PresigningConfig::expires_in(Duration::from_secs(300))?)
                .await?;
            let mut put = http()?.put(req.uri()).header("content-length", size);
            for (name, value) in req.headers() {
                if name != "content-length" && name != "host" {
                    put = put.header(name, value)
                }
            }
            let res = put
                .body(reqwest::Body::wrap_stream(body.into_data_stream()))
                .send()
                .await
                .map_err(|e| e.without_url())?;
            ensure!(res.status().is_success(), "S3 rejected the part");
            Ok(json!({"etag":res.headers().get(header::ETAG).and_then(|v|v.to_str().ok())}))
        }
        .await,
    )
}
pub fn selection(db: &Store, version: &Value, path: &str) -> Result<Vec<Value>> {
    ensure!(version["storage"] != "fileless", "Fileless version. See meta.storage for the external location");
    let mut layers = vec![version.clone()];
    while !s(layers.last().unwrap(), "parent").is_empty() && path.is_empty() {
        let prev = s(layers.last().unwrap(), "parent");
        ensure!(!layers.iter().any(|v| v["id"] == prev), "Cycle in archive");
        layers.push(db.get(&store::version(s(version, "artifact"), prev))?)
    }
    let mut out = vec![];
    for layer in layers.iter().rev() {
        for item in arr(layer, "files") {
            if path.is_empty() || item["path"] == path {
                let mut file = item.clone();
                if layers.len() > 1 {
                    file["path"] = json!(format!("v{}/{}", layer["number"], s(item, "path")))
                }
                out.push(file)
            }
        }
    }
    ensure!(!out.is_empty(), "Not found");
    Ok(out)
}
async fn download(State(app): State<App>, Path(i): Path<usize>, h: HeaderMap) -> Response {
    async {
        let db = app.db.lock().await;
        let (t, a) = ticket(&db, &h)?;
        let f = if t["direction"] == "download" {
            arr(&t, "files").get(i).cloned().context("Not found")?
        } else {
            ensure!(i == 0 && t["storage"] == "tar-zst-incremental", "Forbidden");
            if !a.can(s(&t, "project"), "download") {
                ensure!(a.ask(s(&t, "project")), "Forbidden");
                let r = db.get(&internal("approvals", s(&t, "snapshot_approval")))?;
                ensure!(
                    r["transfer"] == t["id"]
                        && r["status"] == "approved"
                        && r["expires"].as_i64().unwrap_or_default() > now(),
                    "Forbidden"
                );
            }
            let prev = db.get(&version(s(&t, "artifact"), s(&t, "parent")))?;
            selection(&db, &prev, "snapshot.snar")?.remove(0)
        };
        let b = db.bucket.clone();
        drop(db);
        stream(b, &f, &h).await
    }
    .await
    .unwrap_or_else(error)
}
async fn stream(b: Bucket, f: &Value, h: &HeaderMap) -> Result<Response> {
    let range = h.get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let obj = b.client.get_object().bucket(&b.name).key(b.key(s(f, "key"))).set_range(range).send().await?;
    let mut builder = Response::builder()
        .header("accept-ranges", "bytes")
        .header("content-type", "application/octet-stream")
        .header("content-disposition", "attachment")
        .header("content-length", obj.content_length().unwrap_or_default());
    if let Some(range) = obj.content_range() {
        builder = builder.status(206).header("content-range", range)
    }
    Ok(builder.body(Body::from_stream(tokio_util::io::ReaderStream::new(obj.body.into_async_read())))?)
}
pub fn shared(db: &Store, share: &Value) -> Result<(Value, Vec<Value>)> {
    ensure!(
        !yes(share, "revoked") && (share["expires"].is_null() || share["expires"].as_i64().unwrap_or(0) > now()),
        "Not found"
    );
    let v = db.resolve(s(share, "artifact"), s(share, "version"))?;
    ensure!(
        v["storage"] != "tar-zst-incremental" && (v["source"] != "mcp" || share["approved"] == v["id"]),
        "Publication paused"
    );
    let mut files = selection(db, &v, s(share, "path"))?;
    files.retain(|f| f["path"] != "snapshot.snar" || s(&v, "storage").starts_with("files"));
    ensure!(!files.is_empty(), "Not found");
    Ok((v, files))
}
async fn public(State(a): State<App>, Path(token): Path<String>) -> Response {
    response(
        async {
            let db = a.db.lock().await;
            let sh = db.get(&internal("shares", &secret::hash(token)))?;
            let (v, mut files) = shared(&db, &sh)?;
            for f in &mut files {
                sanitize(f, false)
            }
            Ok(json!({"title":sh["title"],"description":sh["description"],"version":v["id"],"files":files}))
        }
        .await,
    )
}
async fn public_file(
    State(a): State<App>,
    Path((token, i)): Path<(String, usize)>,
    Query(q): Query<Fields>,
    h: HeaderMap,
) -> Response {
    async {
        let db = a.db.lock().await;
        let sh = db.get(&internal("shares", &secret::hash(token)))?;
        let (v, files) = shared(&db, &sh)?;
        ensure!(q.get("version") == v["id"].as_str().map(|x| x.to_string()).as_ref(), "Version changed");
        let f = files.get(i).context("Not found")?;
        let b = db.bucket.clone();
        drop(db);
        stream(b, f, &h).await
    }
    .await
    .unwrap_or_else(error)
}
type Fields = HashMap<String, String>;
pub async fn text(db: &mut Store, c: &Config, a: &Actor, v: &Value) -> Result<Value> {
    let mut meta = v.clone();
    meta["storage"] = json!("files");
    meta["direct"] = json!(false);
    let file = if s(v, "path").is_empty() { "note.md" } else { s(v, "path") };
    let body = s(v, "text").as_bytes();
    ensure!(body.len() <= 1024 * 1024, "Use upload for larger files");
    let ticket = prepare(db, c, a, &meta).await?;
    let mut t = db.get(&internal("uploads", s(&ticket, "id")))?;
    manifest(db, &mut t, &json!({"files":[{"path":file,"size":body.len(),"sha256":secret::hash(body)}]})).await?;
    db.bucket.put(s(&t["files"][0], "key"), body.to_vec(), "text/plain").await?;
    t["files"][0]["done"] = json!(true);
    finish(db, &mut t).await
}

async fn web_file(
    State(app): State<App>,
    Path((p, name, ver, i)): Path<(String, String, String, usize)>,
    h: HeaderMap,
) -> Response {
    async {
        let mut db = app.db.lock().await;
        let a = auth::identify(&db, &h, false)?;
        ensure!(a.web() && slug(&p) && slug(&name) && slug(&ver), "Forbidden");
        let target = format!("{p}/{name}");
        let v = db.get(&version(&target, &ver))?;
        let file = arr(&v, "files").get(i).context("Not found")?;
        db.event(&a.id, "download", &target).await?;
        let b = db.bucket.clone();
        drop(db);
        stream(b, file, &h).await
    }
    .await
    .unwrap_or_else(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        for name in ["..", "/root", "foo/../x", "a//b", "C:/file", "C:\\file", "x\n"] {
            assert!(!safe(name))
        }
        assert!(safe("архив/abc file.jpg"))
    }
    #[test]
    fn multipart_boundary() {
        let f = checked_file(&json!({"path":"data","size":33554433,"sha256":"a".repeat(64)})).unwrap();
        assert_eq!(part_len(&f, 1).unwrap(), 33554432);
        assert_eq!(part_len(&f, 2).unwrap(), 1);
        assert!(part_len(&f, 0).is_err());
        assert!(part_len(&f, 3).is_err());
    }
    #[test]
    fn redaction() {
        let mut manifest =
            json!({"meta":{"encryption":{"key_location":"sensitive"}},"files":[{"key":"internal","path":"public"}]});
        sanitize(&mut manifest, false);
        assert_eq!(manifest, json!({"meta":{},"files":[{"path":"public"}]}));
    }
}
