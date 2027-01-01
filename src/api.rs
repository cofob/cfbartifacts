use crate::*;
use transfer::{issue, meta, selection};

pub async fn handle(
    State(app): State<App>,
    Path(action): Path<String>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    response(
        async {
            if let Some(origin) = h.get("origin") {
                ensure!(origin == app.cfg.public_url.as_str(), "Forbidden")
            }
            let mut db = app.db.lock().await;
            let a = auth::identify(&db, &h, false)?;
            dispatch(&app, &mut db, &a, &action, v).await
        }
        .await,
    )
}
pub async fn dispatch(app: &App, db: &mut Store, a: &Actor, op: &str, v: Value) -> Result<Value> {
    let result = run(app, db, a, op, &v).await;
    let target = if !s(&v, "artifact").is_empty() {
        s(&v, "artifact")
    } else if !s(&v, "project").is_empty() {
        s(&v, "project")
    } else {
        s(&v, "id")
    };
    if result.is_err()
        || !matches!(
            op,
            "whoami"
                | "get_permissions"
                | "list_projects"
                | "list_artifacts"
                | "get_artifact"
                | "list_versions"
                | "get_version"
                | "list_files"
                | "search"
                | "list_tags"
                | "read_updates"
                | "list_approvals"
                | "approval_status"
                | "transfers"
                | "upload_status"
                | "connections"
                | "events"
                | "shares"
                | "consent"
                | "storage"
                | "get_cli_instructions"
        )
    {
        let action = if result.is_ok() { op.to_string() } else { format!("failed {op}") };
        db.event(&a.id, &action, target).await?;
    }
    result
}
fn clean(mut v: Value, a: &Actor, p: &str) -> Value {
    sanitize(&mut v, a.can(p, "encryption_info"));
    v
}
fn latest_metadata(row: &mut Value, last: &Value) {
    row["storage"] = last["storage"].clone();
    if last["storage"] == "fileless" {
        row["meta"]["storage"] = last["meta"]["storage"].clone();
    }
}
fn artifact_ref(db: &Store, a: &Actor, input: &str) -> Result<String> {
    let mut ids = db
        .docs
        .values()
        .filter(|v| v["kind"] == "artifact" && a.can(s(v, "project"), "catalog"))
        .map(|v| s(v, "id"))
        .filter(|id| *id == input || id.split_once('/').is_some_and(|(_, name)| name.starts_with(input)));
    let id = ids.next().context("Not found")?;
    if let Some(other) = ids.next() {
        bail!("Ambiguous artifact: {id}, {other}")
    }
    Ok(id.to_owned())
}
async fn run(app: &App, db: &mut Store, a: &Actor, op: &str, v: &Value) -> Result<Value> {
    let c = &app.cfg;
    let id = s(v, "id");
    let p = s(v, "project");
    let mut target = s(v, "artifact");
    let mut tag = s(v, "version");
    if let Some((name, t)) = target.split_once('@') {
        target = name;
        tag = t
    }
    match op {
        "whoami" | "get_permissions" => {
            return Ok(json!({"id":a.id,"name":a.name,"kind":a.kind,"policy":a.policy,"owner":a.owner()}));
        }
        "get_cli_instructions" => return Ok(mcp::install(c)),
        "consent" | "decide" => {
            ensure!(a.web(), "Forbidden");
            return auth::consent(app, op, v).await;
        }
        "logout" => {
            let key = internal("connections", &a.id);
            let mut r = db.get(&key)?;
            r["revoked"] = json!(true);
            db.save(key, r).await?;
            return Ok(json!({"ok":true}));
        }
        "connections" | "events" | "storage" | "sync" | "set_policy" | "revoke_connection" => {
            ensure!(a.web(), "Forbidden");
            match op {
                "sync" => {
                    db.sync().await?;
                    return Ok(json!({"records":db.docs.len()}));
                }
                "storage" => {
                    let mut total = 0;
                    let mut reused = 0;
                    let mut count = 0;
                    for v in db.docs.values().filter(|v| v["kind"] == "version") {
                        count += 1;
                        for f in arr(v, "files") {
                            let len = f["size"].as_u64().unwrap_or_default();
                            if yes(f, "reused") { reused += len } else { total += len }
                        }
                    }
                    return Ok(
                        json!({"bucket":c.s3_bucket,"prefix":c.s3_prefix,"region":c.s3_region,"records":db.docs.len(),"versions":count,"bytes":total,"reused":reused}),
                    );
                }
                "connections" => {
                    let mut items = json!(db.group(op));
                    sanitize(&mut items, false);
                    return Ok(items);
                }
                "events" => return Ok(json!(db.group(op).into_iter().rev().take(500).collect::<Vec<_>>())),
                _ => {
                    let key = internal("connections", id);
                    let mut r = db.get(&key)?;
                    if op == "set_policy" {
                        ensure!(r["kind"] == "mcp" && v["policy"].is_object(), "Invalid grant");
                        r["policy"] = v["policy"].clone()
                    } else {
                        r["revoked"] = json!(true)
                    }
                    db.save(key, r).await?;
                    return Ok(json!({"ok":true}));
                }
            }
        }
        "list_projects" | "list_artifacts" | "search" | "list_tags" => {
            let hits = if op == "search" { db.search(s(v, "query"))? } else { vec![] };
            let mut tags = std::collections::BTreeSet::new();
            let mut list = vec![];
            for (k, r) in &db.docs {
                let project = s(r, "project");
                if !k.starts_with("projects/") || !a.can(project, "catalog") || (!p.is_empty() && project != p) {
                    continue;
                }
                if op == "search" {
                    if !hits.contains(k) {
                        continue;
                    }
                } else if r["kind"] != if op == "list_projects" { "project" } else { "artifact" } {
                    continue;
                }
                if yes(r, "archived") && !yes(v, "archived") {
                    continue;
                }
                let mut row = clean(r.clone(), a, project);
                if r["kind"] == "artifact"
                    && let Ok(last) = db.resolve(s(r, "id"), "latest")
                {
                    row["latest"] = last["number"].clone();
                    row["updated"] = last["completed"].clone();
                    latest_metadata(&mut row, &last);
                    if last["storage"] != "fileless" {
                        row["size"] = json!(arr(&last, "files").iter().filter_map(|f| f["size"].as_u64()).sum::<u64>());
                    }
                }
                for tag in arr(&row["meta"], "tags") {
                    if let Some(tag) = tag.as_str() {
                        tags.insert(tag.to_string());
                    }
                }
                if !s(v, "tag").is_empty() && !arr(&row["meta"], "tags").contains(&v["tag"]) {
                    continue;
                }
                list.push(row)
            }
            if op == "list_tags" {
                return Ok(json!(tags));
            }
            return Ok(json!(list));
        }
        "get_project" | "create_project" | "update_project" => {
            ensure!(slug(p), "Invalid project");
            if op == "get_project" {
                a.require(p, "catalog")?;
                return Ok(clean(db.get(&project(p))?, a, p));
            }
            a.require(p, "projects")?;
            let key = project(p);
            let mut r = if op == "create_project" {
                ensure!(!db.docs.contains_key(&key), "Project exists");
                json!({"kind":"project","id":p,"project":p,"created":timestamp(),"meta":{}})
            } else {
                db.get(&key)?
            };
            r["meta"].as_object_mut().unwrap().extend(meta(v).as_object().unwrap().clone());
            if v["archived"].is_boolean() {
                r["archived"] = v["archived"].clone()
            }
            db.save(key, r.clone()).await?;
            return Ok(clean(r, a, p));
        }
        "read_updates" => {
            return Ok(json!(
                db.group("events")
                    .into_iter()
                    .filter(|e| {
                        let p = s(e, "target").split('/').next().unwrap_or("");
                        s(e, "time") > s(v, "since")
                            && e["actor"] != a.id
                            && db.docs.contains_key(&project(p))
                            && a.can(p, "catalog")
                            && matches!(
                                s(e, "action"),
                                "uploaded"
                                    | "update_project"
                                    | "create_project"
                                    | "update_artifact"
                                    | "archive"
                                    | "unarchive"
                                    | "add_tags"
                                    | "link_artifacts"
                            )
                    })
                    .collect::<Vec<_>>()
            ));
        }
        "prepare_upload" => return transfer::prepare(db, c, a, v).await,
        "save_fileless" => return Ok(clean(transfer::fileless(db, a, v).await?, a, p)),
        "save_text" => return transfer::text(db, c, a, v).await,
        "transfers" => {
            return Ok(json!(
                db.group("uploads")
                    .iter()
                    .filter(|t| a.web() || t["actor"] == a.id)
                    .map(transfer::visible)
                    .collect::<Vec<_>>()
            ));
        }
        "upload_status" | "complete_upload" | "abort_upload" | "resume" => {
            let mut t = db.get(&internal("uploads", id))?;
            ensure!(t["actor"] == a.id || a.web() && op == "abort_upload", "Forbidden");
            if op == "abort_upload" {
                return transfer::abort(db, &mut t).await;
            }
            if t["direction"] == "upload" {
                a.require(s(&t, "project"), "upload")?
            }
            if op == "complete_upload" {
                ensure!(t["direction"] == "upload", "Forbidden");
                return transfer::finish(db, &mut t).await;
            }
            if op == "resume" {
                ensure!(t["status"] != "cancelled", "Forbidden");
                if t["direction"] == "upload" {
                    t["expires"] = json!(now() + 86400)
                } else {
                    ensure!(t["expires"].as_i64().unwrap_or(0) > now(), "Expired transfer")
                }
                return issue(db, c, a, t).await;
            }
            return Ok(transfer::visible(&t));
        }
        "list_approvals" => {
            ensure!(a.owner(), "Forbidden");
            return Ok(json!(db.group("approvals")));
        }
        "approve" | "deny" | "approval_status" => {
            let k = internal("approvals", id);
            let mut req = db.get(&k)?;
            ensure!(a.owner() || a.id == req["actor"], "Forbidden");
            if op != "approval_status" {
                ensure!(
                    a.owner() && req["status"] == "pending" && req["expires"].as_i64().unwrap_or_default() > now(),
                    "Forbidden"
                );
                req["status"] = json!(if op == "approve" { "approved" } else { "denied" });
                req["expires"] = json!(now() + 86400);
                db.save(k, req.clone()).await?;
            } else if req["status"] == "approved" && req["actor"] == a.id {
                ensure!(req["expires"].as_i64().unwrap_or(0) > now(), "Expired approval");
                if let Some(tid) = req["transfer"].as_str() {
                    let t = db.get(&internal("uploads", tid))?;
                    ensure!(t["direction"] == "download", "Approval already used for an incremental upload");
                    return issue(db, c, a, t).await;
                }
                let tid = uid();
                req["transfer"] = json!(tid);
                db.save(k, req.clone()).await?;
                let ver = db.get(&version(s(&req, "artifact"), s(&req, "version")))?;
                let files = selection(db, &ver, s(&req, "path"))?;
                return issue(db,c,a,json!({"direction":"download","id":tid,"approval":id,"actor":a.id,"artifact":req["artifact"],"project":ver["project"],"expires":req["expires"],"version":ver["id"],"storage":ver["storage"],"status":"approved","files":files,"direct":req["direct"]})).await;
            }
            if req["status"] == "pending" && req["expires"].as_i64().unwrap_or_default() <= now() {
                req["status"] = json!("expired")
            }
            return Ok(req);
        }
        "shares" => {
            ensure!(a.owner(), "Forbidden");
            let mut rows = db.group("shares");
            for sh in &mut rows {
                sh["active"] = json!(transfer::shared(db, sh).is_ok())
            }
            return Ok(json!(rows));
        }
        "revoke_share" | "publish_latest" => {
            ensure!(a.owner(), "Forbidden");
            let k = internal("shares", id);
            let mut sh = db.get(&k)?;
            if op == "publish_latest" {
                let latest = db.resolve(s(&sh, "artifact"), "latest")?;
                ensure!(
                    sh["version"] == "latest"
                        && latest["storage"] != "tar-zst-incremental"
                        && latest["storage"] != "fileless"
                        && latest["id"] == v["version"],
                    "Check latest version"
                );
                sh["approved"] = latest["id"].clone()
            } else {
                sh["revoked"] = json!(true)
            }
            db.save(k, sh.clone()).await?;
            return Ok(sh);
        }
        _ => {}
    }
    let target = artifact_ref(db, a, target)?;
    let p = target.split_once('/').unwrap().0;
    let key = artifact(&target);
    let mut art = db.get(&key)?;
    match op {
        "get_artifact" => {
            if let Ok(last) = db.resolve(&target, "latest") {
                latest_metadata(&mut art, &last);
            }
            return Ok(clean(art, a, p));
        }
        "list_versions" => return Ok(clean(json!(db.versions(&target)), a, p)),
        "archive" | "unarchive" | "update_artifact" | "add_tags" | "link_artifacts" => {
            if matches!(op, "archive" | "unarchive") {
                a.require(p, "organize")?;
                art["archived"] = json!(op == "archive")
            } else {
                a.require(p, "metadata")?;
                if op == "update_artifact" {
                    art["meta"].as_object_mut().unwrap().extend(meta(v).as_object().unwrap().clone())
                } else {
                    let k = if op == "add_tags" { "tags" } else { "links" };
                    let mut list = arr(&art["meta"], k).to_vec();
                    for item in arr(v, k) {
                        if !list.contains(item) {
                            list.push(item.clone())
                        }
                    }
                    art["meta"][k] = json!(list)
                }
            }
            db.save(key, art.clone()).await?;
            return Ok(clean(art, a, p));
        }
        _ => {}
    }
    let ver = db.resolve(&target, tag)?;
    let path = s(v, "path");
    match op {
        "get_version" => Ok(clean(ver, a, p)),
        "list_files" if ver["storage"] == "fileless" => {
            Ok(json!({"files":[],"entries":[],"storage":ver["meta"]["storage"],"fileless":true}))
        }
        "list_files" => Ok(clean(json!({"files":ver["files"],"entries":ver["entries"]}), a, p)),
        "get_restore_instructions" if ver["storage"] == "fileless" => {
            Ok(json!({"version":ver["id"],"restore":ver["meta"]["storage"],"storage":"fileless"}))
        }
        "get_restore_instructions" => {
            Ok(json!({"version":ver["id"],"restore":ver["restore"],"storage":ver["storage"],"parent":ver["parent"]}))
        }
        "create_share" => {
            ensure!(a.owner() && ver["storage"] != "tar-zst-incremental", "Forbidden");
            let token = secret::random();
            let hash = secret::hash(&token);
            let mut sh = json!({"id":hash,"version":if yes(v,"latest"){"latest"}else{s(&ver,"id")},"artifact":target,"approved":ver["id"],"path":path,"created":timestamp(),"expires":v["expires"],"title":v["title"].as_str().unwrap_or(s(&art["meta"],"title")),"description":s(v,"description")});
            transfer::shared(db, &sh)?;
            db.save(internal("shares", &hash), sh.clone()).await?;
            sh["url"] = json!(format!("{}/s/{token}", c.public_url));
            Ok(sh)
        }
        "read_file" | "prepare_download" | "request_download" => {
            let files = selection(db, &ver, path)?;
            if a.ask(p) {
                let rid = uid();
                let mut summary = json!(files);
                sanitize(&mut summary, false);
                let req = json!({"id":rid,"actor":a.id,"connector":a.name,"artifact":target,"version":ver["id"],"files":summary,"reason":s(v,"reason"),"path":path,"status":"pending","direct":yes(v,"direct"),"expires":now()+1800,"url":format!("{}/approvals?request={rid}",c.public_url)});
                db.save(internal("approvals", &rid), req.clone()).await?;
                return Ok(req);
            }
            a.require(p, "download")?;
            if op == "read_file" {
                ensure!(
                    files.len() == 1 && files[0]["size"].as_u64().unwrap_or(u64::MAX) <= 262144,
                    "Select one text file up to 256 KiB"
                );
                let data = db.bucket.bytes(s(&files[0], "key")).await?;
                return Ok(json!({"text":std::str::from_utf8(&data)?}));
            }
            issue(db,c,a,json!({"direction":"download","id":uid(),"actor":a.id,"artifact":target,"project":p,"version":ver["id"],"storage":ver["storage"],"files":files,"direct":yes(v,"direct"),"status":"ready","expires":now()+86400})).await
        }
        _ => bail!("Not found"),
    }
}
