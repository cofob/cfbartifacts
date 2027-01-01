use crate::*;
use aws_sdk_s3::{
    Client,
    config::{BehaviorVersion, Credentials, Region},
    primitives::ByteStream,
};
use aws_smithy_http_client::{
    Builder,
    tls::{Provider, TlsContext, TrustStore, rustls_provider::CryptoMode},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use rusqlite::Connection;
use std::collections::BTreeMap;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub public_url: String,
    pub listen: String,
    pub data_dir: String,
    pub owner_sub: String,
    pub oidc_issuer: String,
    pub oidc_client_id: String,
    pub oidc_client_secret: String,
    pub s3_bucket: String,
    pub s3_region: String,
    pub s3_endpoint: String,
    pub s3_prefix: String,
    pub s3_access_key_id: String,
    pub s3_secret_access_key: String,
    pub s3_path_style: bool,
    pub releases_url: String,
}

impl Config {
    pub fn load() -> Result<Self> {
        let file = std::env::var("CFBARTIFACTS_CONFIG").unwrap_or("config.toml".into());
        let mut table = match std::fs::read_to_string(&file) {
            Ok(raw) => raw.parse::<toml::Table>()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && std::env::var_os("CFBARTIFACTS_CONFIG").is_none() => {
                toml::Table::new()
            }
            Err(e) => return Err(e.into()),
        };
        for (key, value) in std::env::vars() {
            let Some(key) = key.strip_prefix("CFBARTIFACTS_") else { continue };
            let key = key.to_lowercase();
            let (name, value) = if let Some(name) = key.strip_suffix("_file") {
                (name, std::fs::read_to_string(value)?.trim_end().to_owned())
            } else {
                (key.as_str(), value)
            };
            table.insert(
                name.into(),
                if name == "s3_path_style" { value.parse::<bool>()?.into() } else { value.into() },
            );
        }
        let mut cfg: Self = table.try_into()?;
        cfg.public_url = cfg.public_url.trim_end_matches('/').into();
        if cfg.listen.is_empty() {
            cfg.listen = "127.0.0.1:8080".into()
        }
        if cfg.data_dir.is_empty() {
            cfg.data_dir = "data".into()
        }
        if cfg.s3_region.is_empty() {
            cfg.s3_region = "us-east-1".into()
        }
        if cfg.oidc_client_id.is_empty() {
            cfg.oidc_client_id = "cfbartifacts".into()
        }
        if cfg.releases_url.is_empty() {
            cfg.releases_url = "https://github.com/cofob/cfbartifacts/releases/latest/download".into()
        }
        if !cfg.s3_prefix.is_empty() {
            cfg.s3_prefix = format!("{}/", cfg.s3_prefix.trim_matches('/'))
        }
        ensure!(
            !cfg.s3_bucket.is_empty() && !cfg.s3_access_key_id.is_empty() && !cfg.s3_secret_access_key.is_empty(),
            "Configure S3 bucket and credentials"
        );
        Ok(cfg)
    }
}

#[derive(Clone)]
pub struct Bucket {
    pub client: Client,
    pub name: String,
    pub prefix: String,
}
impl Bucket {
    pub fn new(c: &Config) -> Result<Self> {
        let mut roots = TrustStore::empty();
        for cert in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
            roots.add_pem_certificate(format!(
                "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
                BASE64_STANDARD.encode(cert)
            ));
        }
        let tls = TlsContext::builder().with_trust_store(roots).build()?;
        let http = Builder::new().tls_provider(Provider::Rustls(CryptoMode::Ring)).tls_context(tls).build_https();
        let mut builder = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .credentials_provider(Credentials::new(&c.s3_access_key_id, &c.s3_secret_access_key, None, None, "config"))
            .request_checksum_calculation(aws_sdk_s3::config::RequestChecksumCalculation::WhenRequired)
            .http_client(http)
            .region(Region::new(c.s3_region.clone()))
            .force_path_style(c.s3_path_style);
        if !c.s3_endpoint.is_empty() {
            builder = builder.endpoint_url(&c.s3_endpoint)
        }
        Ok(Self { client: Client::from_conf(builder.build()), name: c.s3_bucket.clone(), prefix: c.s3_prefix.clone() })
    }
    pub fn key(&self, path: &str) -> String {
        format!("{}{path}", self.prefix)
    }
    pub async fn put(&self, path: &str, body: impl Into<ByteStream>, mime: &str) -> Result<()> {
        self.client
            .put_object()
            .bucket(&self.name)
            .key(self.key(path))
            .content_type(mime)
            .body(body.into())
            .send()
            .await?;
        Ok(())
    }
    pub async fn bytes(&self, path: &str) -> Result<bytes::Bytes> {
        Ok(self
            .client
            .get_object()
            .bucket(&self.name)
            .key(self.key(path))
            .send()
            .await?
            .body
            .collect()
            .await?
            .into_bytes())
    }
    pub async fn digest(&self, path: &str) -> Result<String> {
        use sha2::{Digest, Sha256};
        let mut body = self.client.get_object().bucket(&self.name).key(self.key(path)).send().await?.body;
        let mut h = Sha256::new();
        while let Some(chunk) = body.next().await {
            h.update(chunk?)
        }
        Ok(format!("{:x}", h.finalize()))
    }
}

/// One writer per prefix. The in-memory map and FTS index can both be rebuilt from S3.
pub struct Store {
    pub owner: String,
    pub bucket: Bucket,
    pub docs: BTreeMap<String, Value>,
    index: Connection,
}
pub fn internal(kind: &str, id: &str) -> String {
    format!("_cfbartifacts/{kind}/{id}.json")
}
pub fn project(p: &str) -> String {
    format!("projects/{p}/project.json")
}
pub fn artifact(a: &str) -> String {
    format!("projects/{}/artifact.json", base(a))
}
pub fn base(a: &str) -> String {
    a.replacen('/', "/artifacts/", 1)
}
pub fn version(a: &str, v: &str) -> String {
    format!("projects/{}/versions/{v}/version.json", base(a))
}
fn is_record(k: &str) -> bool {
    let parts: Vec<_> = k.split('/').collect();
    matches!(
        parts.as_slice(),
        ["projects", _, "project.json"]
            | ["projects", _, "artifacts", _, "artifact.json"]
            | ["projects", _, "artifacts", _, "versions", _, "version.json"]
            | ["_cfbartifacts", _, _]
    ) && k.ends_with(".json")
}
impl Store {
    pub async fn load(cfg: &Config) -> Result<Self> {
        std::fs::create_dir_all(&cfg.data_dir)?;
        let mut store = Self {
            owner: secret::hash(format!("{}\0{}", cfg.oidc_issuer, cfg.owner_sub)),
            bucket: Bucket::new(cfg)?,
            docs: BTreeMap::new(),
            index: Connection::open(std::path::Path::new(&cfg.data_dir).join("index.sqlite"))?,
        };
        store.sync().await?;
        Ok(store)
    }
    pub async fn sync(&mut self) -> Result<()> {
        let b = &self.bucket;
        let mut pages = b.client.list_objects_v2().bucket(&b.name).prefix(&b.prefix).into_paginator().send();
        self.index.execute_batch(
            "CREATE TABLE IF NOT EXISTS metadata (id TEXT PRIMARY KEY, etag TEXT NOT NULL, doc TEXT NOT NULL)",
        )?;
        let mut keys = vec![];
        let mut docs = BTreeMap::new();
        while let Some(page) = pages.next().await {
            for file in page?.contents() {
                if let Some(k) = file.key().and_then(|k| k.strip_prefix(&b.prefix)).filter(|k| is_record(k)) {
                    let etag = file.e_tag().unwrap_or_default();
                    // Session and authorization records are always fetched from the bucket.
                    if k.starts_with("projects/")
                        && !etag.is_empty()
                        && let Ok(raw) =
                            self.index.query_row("SELECT doc FROM metadata WHERE id=? AND etag=?", [k, etag], |row| {
                                row.get::<_, String>(0)
                            })
                        && let Ok(v) = serde_json::from_str::<Value>(&raw)
                        && v["schema"] == 1
                    {
                        docs.insert(k.to_owned(), v);
                        continue;
                    }
                    keys.push((k.to_owned(), etag.to_owned()))
                }
            }
        }
        use futures_util::{StreamExt, TryStreamExt, stream};
        let changed: Vec<_> = stream::iter(keys)
            .map(|(key, etag)| async move {
                let data = b.bytes(&key).await?;
                let doc: Value = serde_json::from_slice(&data).with_context(|| format!("Invalid metadata in {key}"))?;
                ensure!(doc["schema"] == 1, "Unknown schema in {key}");
                Ok::<_, anyhow::Error>((key, etag, doc))
            })
            .buffer_unordered(12)
            .try_collect()
            .await?;
        let tx = self.index.transaction()?;
        for (k, etag, doc) in changed {
            if k.starts_with("projects/") {
                tx.execute("INSERT OR REPLACE INTO metadata VALUES (?,?,?)", [&k, &etag, &doc.to_string()])?;
            }
            docs.insert(k, doc);
        }
        tx.commit()?;
        self.index.execute_batch(
            "DROP TABLE IF EXISTS search; CREATE VIRTUAL TABLE search USING fts5(id UNINDEXED, content);",
        )?;
        for (k, v) in &docs {
            self.index_doc(k, v)?
        }
        self.docs = docs;
        Ok(())
    }
    fn index_doc(&self, k: &str, v: &Value) -> Result<()> {
        if k.starts_with("projects/") {
            self.index.execute("DELETE FROM search WHERE id=?", [k])?;
            let mut clean = v.clone();
            sanitize(&mut clean, false);
            self.index.execute("INSERT INTO search VALUES (?,?)", [k, &clean.to_string()])?;
        }
        Ok(())
    }
    pub fn search(&self, q: &str) -> Result<Vec<String>> {
        let terms =
            q.split_whitespace().map(|t| format!("\"{}\"*", t.replace('"', "\"\""))).collect::<Vec<_>>().join(" ");
        if terms.is_empty() {
            return Ok(vec![]);
        }
        Ok(self
            .index
            .prepare("SELECT id FROM search WHERE search MATCH ? ORDER BY rank")?
            .query_map([terms], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub async fn save(&mut self, k: String, mut v: Value) -> Result<()> {
        ensure!(is_record(&k), "invalid record path");
        if k.starts_with("_cfbartifacts/connections/") && !self.docs.contains_key(&k) {
            v["owner"] = json!(self.owner);
        }
        v["schema"] = json!(1);
        self.bucket.put(&k, serde_json::to_vec_pretty(&v)?, "application/json").await?;
        self.docs.insert(k.clone(), v.clone());
        self.index_doc(&k, &v)
    }
    pub fn get(&self, k: &str) -> Result<Value> {
        self.docs.get(k).cloned().context("Not found")
    }
    pub fn group(&self, kind: &str) -> Vec<Value> {
        let prefix = format!("_cfbartifacts/{kind}/");
        self.docs.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(_, v)| v.clone()).collect()
    }
    pub async fn event(&mut self, actor: &str, action: &str, target: &str) -> Result<()> {
        let id = format!("{}-{}", now(), uid());
        self.save(
            internal("events", &id),
            json!({"id":id,"time":timestamp(),"actor":actor,"action":action,"target":target}),
        )
        .await
    }
    pub fn versions(&self, a: &str) -> Vec<Value> {
        let mut items: Vec<_> =
            self.docs.values().filter(|v| v["kind"] == "version" && v["artifact"] == a).cloned().collect();
        items.sort_by_key(|v| v["number"].as_u64());
        items
    }
    pub fn resolve(&self, a: &str, tag: &str) -> Result<Value> {
        let list = self.versions(a);
        if tag.is_empty() || tag == "latest" {
            return list.last().cloned().context("No complete version");
        }
        let mut matches =
            list.into_iter().filter(|v| s(v, "id").starts_with(tag) || format!("v{}", v["number"]) == tag);
        let doc = matches.next().context("Version not found")?;
        ensure!(matches.next().is_none(), "Ambiguous version");
        Ok(doc)
    }
}
pub fn sanitize(v: &mut Value, keys: bool) {
    match v {
        Value::Object(o) => {
            for name in ["key", "upload_id", "ticket_hash", "access", "refresh", "old", "token_hash", "snapshot_key"] {
                o.remove(name);
            }
            if !keys {
                o.remove("encryption");
            }
            for child in o.values_mut() {
                sanitize(child, keys)
            }
        }
        Value::Array(a) => {
            for item in a {
                sanitize(item, keys)
            }
        }
        _ => {}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_files_are_never_metadata() {
        assert!(!is_record("projects/a/artifacts/b/versions/c/files/version.json"));
        assert!(is_record(&version("a/b", "c")));
    }
}
